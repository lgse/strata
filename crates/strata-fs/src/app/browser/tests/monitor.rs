// SPDX-License-Identifier: MIT

use super::*;

mod departing_source;
mod departures;
mod filter_index;
mod lifecycle;
mod local_departures;
mod notifications;

use departing_source::*;

fn open_path(browser: &Browser) -> Vec<Location> {
    (0..).map_while(|d| browser.location_at(d)).collect()
}
