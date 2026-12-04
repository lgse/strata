// SPDX-License-Identifier: MIT

use std::{cell::Cell, collections::HashSet, fs::File, io::Read, path::Path, rc::Rc};

use gio::prelude::*;
use rune::Tx;
use strata_components::mount_prompts::{
    BlockingProcess, Choice, MountRequest, MountResponse, ProcessesRequest,
};
use strata_core::i18n::tr;

use super::{PendingPrompts, question_choices};
use crate::{
    App,
    mount_prompts::{PromptTicket, next_id, open_prompt, update_processes_prompt},
    slots::WeakLater,
};

/// Upper bound on bytes read from a `/proc/<pid>` file so huge command lines cannot bloat memory.
const MAX_PROC_READ_BYTES: u64 = 4096;

/// Tracks the active `show-processes` prompt and invalidates stale async `/proc` reads.
#[derive(Clone, Default)]
pub(super) struct ProcessesState {
    active_id: Rc<Cell<Option<u64>>>,
    generation: Rc<Cell<u64>>,
}

impl ProcessesState {
    pub(super) fn invalidate(&self) {
        self.active_id.set(None);
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    fn next_generation(&self) -> u64 {
        let next = self.generation.get().wrapping_add(1);
        self.generation.set(next);
        next
    }
}

struct Delivery {
    later: WeakLater<App>,
    pending: PendingPrompts,
    state: ProcessesState,
    op: gio::MountOperation,
    generation: u64,
}

pub(super) fn connect_show_processes(
    operation: &gio::MountOperation,
    later: WeakLater<App>,
    pending: PendingPrompts,
    state: ProcessesState,
) {
    operation.connect_local("show-processes", false, move |values| {
        let op = values.first()?.get::<gio::MountOperation>().ok()?;
        let message = values
            .get(1)
            .and_then(|v| v.get::<Option<String>>().ok())
            .flatten()
            .unwrap_or_default();
        let pids = values.get(2).map(extract_pids).unwrap_or_default();
        let raw_choices = values
            .get(3)
            .and_then(|v| v.get::<glib::StrV>().ok())
            .unwrap_or_default();
        op.stop_signal_emission_by_name("show-processes");

        if later.upgrade().is_none() {
            if state.active_id.get().is_none() {
                op.reply(gio::MountOperationResult::Aborted);
            }
            return None;
        }

        let choices = question_choices(&raw_choices, false);
        let generation = state.next_generation();
        let delivery = Delivery {
            later: later.clone(),
            pending: Rc::clone(&pending),
            state: state.clone(),
            op,
            generation,
        };

        if pids.is_empty() {
            deliver_processes_prompt(delivery, message, Vec::new(), choices);
            return None;
        }

        let unknown = tr("Unknown process");
        glib::MainContext::default().spawn_local(async move {
            let processes = gio::spawn_blocking(move || {
                pids.into_iter()
                    .map(|pid| inspect_process_in(Path::new("/proc"), pid, &unknown))
                    .collect()
            })
            .await
            .unwrap_or_default();
            deliver_processes_prompt(delivery, message, processes, choices);
        });
        None
    });
}

fn deliver_processes_prompt(
    delivery: Delivery,
    message: String,
    processes: Vec<BlockingProcess>,
    choices: Vec<Choice>,
) {
    if delivery.generation != delivery.state.generation.get() {
        return;
    }
    let Some(strong) = delivery.later.upgrade() else {
        if delivery.state.active_id.get().is_none() {
            delivery.op.reply(gio::MountOperationResult::Aborted);
        }
        return;
    };

    let request = ProcessesRequest {
        message,
        processes,
        choices,
    };
    if let Some(existing_id) = delivery.state.active_id.get() {
        strong.then(move |app: &mut App, _: &mut Tx| {
            update_processes_prompt(app, existing_id, request);
            true
        });
        return;
    }

    let id = next_id();
    delivery.state.active_id.set(Some(id));
    let withdrawn = Rc::new(Cell::new(false));
    delivery
        .pending
        .borrow_mut()
        .push((id, Rc::clone(&withdrawn)));
    let reply_state = delivery.state.clone();
    let reply_op = delivery.op;
    let ticket = PromptTicket::new(id, withdrawn, move |response| {
        reply_state.invalidate();
        match response {
            MountResponse::Choice(index) => {
                reply_op.set_choice(i32::try_from(index).unwrap_or(i32::MAX));
                reply_op.reply(gio::MountOperationResult::Handled);
            }
            _ => {
                reply_op.reply(gio::MountOperationResult::Aborted);
            }
        }
    });
    strong.then(move |app: &mut App, _: &mut Tx| {
        open_prompt(app, MountRequest::Processes(request), ticket);
        true
    });
}

#[expect(
    unsafe_code,
    reason = "GIO's show-processes signal passes PIDs in a boxed GArray<GPid> with no safe glib-rs wrapper"
)]
pub(super) fn extract_pids(value: &glib::Value) -> Vec<u32> {
    use glib::translate::{FromGlib, ToGlibPtr};

    // SAFETY: `g_array_get_type` returns the static `GType` for `GArray`.
    let raw_type = unsafe { glib::ffi::g_array_get_type() };
    // SAFETY: `raw_type` is the valid `GType` returned by `g_array_get_type`.
    let expected_type = unsafe { glib::Type::from_glib(raw_type) };
    if value.type_() != expected_type {
        return Vec::new();
    }
    // SAFETY: `value` was verified to hold `G_TYPE_ARRAY`; `g_value_get_boxed` returns a
    // borrowed `*mut GArray` (or null) valid for the lifetime of `value`.
    let array = unsafe {
        glib::gobject_ffi::g_value_get_boxed(value.to_glib_none().0) as *mut glib::ffi::GArray
    };
    if array.is_null() {
        return Vec::new();
    }
    // SAFETY: `array` is a valid non-null `GArray`. Verifying the element size matches `GPid`
    // ensures every element read below stays within the array's backing allocation.
    let elem_size = unsafe { glib::ffi::g_array_get_element_size(array) as usize };
    if elem_size != std::mem::size_of::<glib::ffi::GPid>() {
        return Vec::new();
    }
    // SAFETY: `array` is a valid non-null `GArray` header initialized by GLib.
    let header = unsafe { *array };
    let (data, len) = (header.data, header.len as usize);
    if data.is_null() || len == 0 {
        return Vec::new();
    }

    let mut pids = Vec::with_capacity(len);
    let mut seen = HashSet::with_capacity(len);
    for i in 0..len {
        // SAFETY: `data` points to `len` contiguous `GPid` elements and `i < len`.
        let elem_ptr = unsafe { data.cast::<glib::ffi::GPid>().add(i) };
        // SAFETY: `elem_ptr` is within the `GArray` buffer; `read_unaligned` avoids alignment
        // requirements on `GArray::data`.
        let raw_pid = unsafe { elem_ptr.read_unaligned() };
        if let Ok(pid) = u32::try_from(raw_pid)
            && pid > 0
            && seen.insert(pid)
        {
            pids.push(pid);
        }
    }
    pids
}

fn read_proc_file(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PROC_READ_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

pub(super) fn inspect_process_in(
    proc_root: &Path,
    pid: u32,
    fallback_name: &str,
) -> BlockingProcess {
    let dir = proc_root.join(pid.to_string());
    let comm = read_proc_file(&dir.join("comm")).and_then(|bytes| {
        let text = String::from_utf8_lossy(&bytes);
        let cleaned = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        (!cleaned.is_empty()).then(|| cleaned.to_owned())
    });
    let cmdline_args = read_proc_file(&dir.join("cmdline")).map(|bytes| {
        bytes
            .split(|&b| b == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect::<Vec<_>>()
    });
    let command = cmdline_args.as_ref().and_then(|args| {
        let joined = args.join(" ").replace(['\r', '\n'], " ");
        let trimmed = joined.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    });
    let name = comm
        .or_else(|| {
            cmdline_args
                .as_deref()
                .and_then(|args| args.first())
                .and_then(|argv0| {
                    Path::new(argv0)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                })
                .filter(|n| !n.trim().is_empty())
        })
        .unwrap_or_else(|| fallback_name.to_owned());

    BlockingProcess { pid, name, command }
}
