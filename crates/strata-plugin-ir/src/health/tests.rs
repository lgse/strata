// SPDX-License-Identifier: MIT

use super::PluginMetrics;

#[test]
fn plugin_metrics_merge_from_accumulates_sidebar_counters() {
    let mut base = PluginMetrics {
        opens: 1,
        annotations: 2,
        sidebar_refreshes: 3,
        search_queries: 5,
        last_sidebar_us: 400,
        last_search_us: 900,
        ..PluginMetrics::default()
    };
    let sibling = PluginMetrics {
        actions: 4,
        sidebar_refreshes: 7,
        search_queries: 6,
        errors: 1,
        last_sidebar_us: 1200,
        last_search_us: 300,
        ..PluginMetrics::default()
    };
    base.merge_from(&sibling);
    assert_eq!(base.opens, 1);
    assert_eq!(base.actions, 4);
    assert_eq!(base.annotations, 2);
    assert_eq!(base.sidebar_refreshes, 10);
    assert_eq!(base.search_queries, 11);
    assert_eq!(base.errors, 1);
    assert_eq!(base.last_sidebar_us, 1200);
    assert_eq!(base.last_search_us, 900);
}
