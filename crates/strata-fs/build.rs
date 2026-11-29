// SPDX-License-Identifier: MIT

fn main() {
    #[cfg(feature = "test-support")]
    glib_build_tools::compile_resources(
        &["../../data"],
        "test-resources.gresource.xml",
        "strata.gresource",
    );
}
