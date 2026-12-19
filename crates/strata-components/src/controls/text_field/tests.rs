// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Runtime, TextEdit, col};
use rune_kit::TextInput;
use strata_kit::look::Look;

use super::{text_input, without_text_drag};

type Field = fn(&Host) -> El;

struct Host {
    look: Look,
    edit: TextEdit,
    field: Field,
}

fn view(host: &Host, _: &mut Cx<Host>) -> El {
    col().child((host.field)(host))
}

fn kit_field(host: &Host) -> El {
    TextInput::new(&host.edit)
        .on_edit(|host: &mut Host| &mut host.edit)
        .build(&host.look.kit)
}

/// Whether Rune would bind its own data device for a window showing `field`.
fn binds_a_data_device(field: Field) -> bool {
    let host = Host {
        look: Look::fallback(false),
        edit: TextEdit::new("name"),
        field,
    };
    let mut rt = Runtime::new(host, view, (400.0, 200.0), Env::new(false, 1.0));
    // As a windowed host: no field counts as a drag source without it.
    rt.set_os_drag(true);
    rt.frame(0.0);
    rt.core().has_drop_targets() || rt.core().has_drag_out()
}

#[test]
fn fields_leave_the_data_device_to_the_drop_shim() {
    assert!(binds_a_data_device(kit_field));

    let ours: [(&str, Field); 2] = [
        ("text_input", |host| {
            text_input(&host.edit, host.look.kit.ty.ui).on_edit(|host: &mut Host| &mut host.edit)
        }),
        ("rune-kit field", |host| without_text_drag(kit_field(host))),
    ];
    for (name, field) in ours {
        assert!(!binds_a_data_device(field), "{name}");
    }
}
