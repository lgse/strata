// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

/// `c` lowercased for search. `İ` and `ı` fold to `i`, so either spelling matches.
pub fn search_lowercase(c: char) -> std::char::ToLowercase {
    undotted(c).to_lowercase()
}

/// `text` lowercased for search, folded as [`search_lowercase`] folds each character.
pub fn search_fold(text: &str) -> String {
    text.chars()
        .map(undotted)
        .collect::<String>()
        .to_lowercase()
}

fn undotted(c: char) -> char {
    match c {
        'İ' | 'ı' => 'i',
        c => c,
    }
}
