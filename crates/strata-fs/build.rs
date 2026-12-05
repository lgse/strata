// SPDX-License-Identifier: MIT

fn main() {
    println!("cargo::rustc-check-cfg=cfg(kani)");
    #[cfg(feature = "test-support")]
    glib_build_tools::compile_resources(
        &["../../data"],
        "test-resources.gresource.xml",
        "strata.gresource",
    );
}
