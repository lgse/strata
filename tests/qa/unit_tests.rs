// SPDX-License-Identifier: MIT

macro_rules! unit_tests {
    ($($module:ident :: $name:ident),* $(,)?) => {
        pub(crate) const UNIT_TESTS: &[(&str, fn())] =
            &[$((stringify!($name), crate::$module::$name)),*];
    };
}

unit_tests! {
    scenario_tests::repository_scenarios_smoke_and_harness_invariants,
    scenario_tests::header_validation_and_known_bug_invariants,
    scenario_tests::quality_rubric_and_harness_scheduling,
    step_tests::variables_notes_and_step_schema_validation,
    step_tests::fs_containment_hold_and_zipcrypto_safety,
    step_tests::heif_brand_process_exit_and_screen_fallback,
}
