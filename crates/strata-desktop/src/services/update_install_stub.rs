// SPDX-License-Identifier: MIT

use std::sync::mpsc::{self, Receiver};

pub use super::update_types::{
    InstallCancel, InstallRequest, UpdateInstall, UpdateMethod, rollback_path,
};

pub fn update_method() -> UpdateMethod {
    UpdateMethod::Notify
}

pub fn install_update(_request: InstallRequest, _cancel: InstallCancel) -> Receiver<UpdateInstall> {
    let (sender, receiver) = mpsc::channel();
    let _sent = sender.send(UpdateInstall::Failed(
        "Online features are disabled in this build.".to_owned(),
    ));
    receiver
}
