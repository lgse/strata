// SPDX-License-Identifier: MIT

use crate::keys::{Binding, Command, Key};

catalog! {
    listed {
        OPEN_CONTAINING_FOLDER: Command "open_containing_folder" = Binding::alt(Key::Return);
    }
    tenxer_only {
        /// The second **d** of **d d**: confirms the 10xer Move to Trash dialog.
        TENXER_DELETE_CONFIRM: Command "confirm_trash" = Binding::plain(Key::d),
            after super::MOVE_TO_TRASH;
    }
    unlisted {
        // The Ctrl+K footer names these while it offers more than one search source.
        NEXT_SEARCH_SOURCE: Command "next_search_source" = Binding::plain(Key::Tab),
            live in both;
        PREVIOUS_SEARCH_SOURCE: Command "previous_search_source" = Binding::shift(Key::Tab),
            live in both;
    }
}
