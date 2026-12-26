// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn locale_resolution_plurals_and_language_serialization() {
    for (lang_env, all, msg, lang, exp) in [
        ("", "", "", "fr_CA.UTF-8", "fr"),
        ("", "de_DE.UTF-8", "fr_FR", "ja_JP", "de"),
        ("", "", "ko_KR", "en_US", "ko"),
        ("xx:ru_RU:fr", "", "", "de_DE", "ru"),
        ("fr", "C", "", "de_DE", "en"),
        ("ja", "", "", "C.UTF-8", "ja"),
        ("", "", "", "pt_BR.UTF-8", "pt-BR"),
        ("", "", "", "pt-PT", "pt-PT"),
        ("", "", "", "pt_AO.UTF-8", "pt-PT"),
        ("pt", "", "", "en_US.UTF-8", "pt-PT"),
        ("", "zh_HK.UTF-8", "", "en_US", "zh-TW"),
        ("zh-Hans", "", "", "en_US.UTF-8", "zh-CN"),
        ("", "", "", "tr_TR.UTF-8", "tr"),
        ("", "", "", "pl_PL.UTF-8", "pl"),
        ("", "", "", "sv_SE.UTF-8", "sv"),
        ("", "", "", "cs_CZ.UTF-8", "cs"),
        ("", "", "", "nl_BE.UTF-8", "nl"),
        ("", "", "", "uk_UA.UTF-8", "uk"),
        ("", "", "", "unsupported", "en"),
    ] {
        assert_eq!(resolve_locale(lang_env, all, msg, lang), exp);
    }
    assert_eq!(
        serde_json::from_str::<Language>("\"future\"").expect("ok"),
        Language::Auto
    );

    for (loc, n, exp) in [
        ("ru", 1, "one"),
        ("ru", 2, "few"),
        ("ru", 11, "many"),
        ("ru", 21, "one"),
        ("pl", 1, "one"),
        ("pl", 5, "many"),
        ("pl", 12, "many"),
        ("pl", 21, "many"),
        ("pl", 22, "few"),
        ("fr", 0, "one"),
        ("fr", 2, "other"),
        ("en", 0, "other"),
        ("en", 1, "one"),
        ("sv", 0, "other"),
        ("sv", 1, "one"),
        ("sv", 2, "other"),
        ("cs", 0, "other"),
        ("cs", 1, "one"),
        ("cs", 4, "few"),
        ("cs", 5, "other"),
        ("cs", 22, "other"),
        ("pt-BR", 0, "one"),
        ("pt-PT", 0, "other"),
        ("pt-PT", 1, "one"),
        ("nl", 1, "one"),
        ("nl", 2, "other"),
        ("uk", 5, "many"),
        ("uk", 12, "many"),
        ("uk", 21, "one"),
        ("uk", 22, "few"),
        ("ja", 1, "other"),
    ] {
        assert_eq!(plural_category(loc, n), exp);
    }
    assert_eq!(
        rust_i18n::t!("counts.items.few", locale = "ru", count = 22),
        "22 элемента"
    );
    assert_eq!(
        rust_i18n::t!("counts.files.other", locale = "ja", count = 3),
        "3 個のファイル"
    );
    let raw = "Language %{value2} <&> 日本語.txt";
    let got = rust_i18n::t!(
        "This runs “%{value1}” on %{value2}.",
        locale = "en",
        value1 = raw,
        value2 = "1 file"
    );
    assert_eq!(
        got,
        "This runs “Language %{value2} <&> 日本語.txt” on 1 file."
    );
    assert_eq!(
        rust_i18n::t!("Language", locale = "unsupported"),
        "Language"
    );
}

#[test]
fn formatting_lists_sentences_sizes_numbers_and_durations() {
    let items = || ["2 folders", "3 files"].map(str::to_owned);
    assert_eq!(list_in("en", items()), "2 folders, 3 files");
    assert_eq!(list_in("ja", items()), "2 folders、3 files");
    assert_eq!(list_in("en", []), "");
    assert_eq!(capitalize_first("с ошибкой".into()), "С ошибкой");
    assert_eq!(capitalize_first("0 件".into()), "0 件");
    assert_eq!(
        capitalize_first_in("tr", "işlenmeyen 2 öğe".into()),
        "İşlenmeyen 2 öğe"
    );
    assert_eq!(capitalize_first_in("en", "items".into()), "Items");
    assert_eq!(uppercase_in("tr", "Dosya işlemleri"), "DOSYA İŞLEMLERİ");
    assert_eq!(uppercase_in("en", "Editing"), "EDITING");
    assert_eq!(lowercase_in("tr", "IŞIK İzni"), "ışık izni");
    assert_eq!(
        join_sentences_in("zh-CN", "复制失败。", "请重试。"),
        "复制失败。请重试。"
    );
    assert_eq!(
        join_sentences_in("zh-CN", "权限不足", "请重试。"),
        "权限不足。请重试。"
    );

    for (loc, b, exp) in [
        ("en", 1_500, "1.5 kB"),
        ("en", 999_960, "1 MB"),
        ("en", 900_000_000_000, "900 GB"),
        ("en", 1_000_000_000_000, "1 TB"),
        ("en", 1_417_000_000_000, "1.4 TB"),
        ("de", 1_500, "1,5 kB"),
        ("fr", 6, "6 o"),
        ("fr", 30_800_000_000, "30,8 Go"),
        ("ru", 12_300_000, "12,3 МБ"),
        ("tr", 1_500, "1,5 kB"),
    ] {
        assert_eq!(file_size_in(loc, b), exp);
    }
    assert_eq!(transfer_rate_in("en", 1_000), "1 kB/s");
    assert_eq!(transfer_rate_in("ru", 128_500_000), "128,5 МБ/с");

    for (loc, n, exp) in [
        ("en", 3_000, "3,000 files"),
        ("de", 3_000, "3.000 Dateien"),
        ("es", 3_000, "3000 archivos"),
        ("es", 60_000, "60.000 archivos"),
        ("fr", 60_000, "60\u{202f}000 fichiers"),
        ("hu", 3_000, "3\u{a0}000 fájl"),
        ("tr", 3_000, "3.000 dosya"),
        ("pl", 3_000, "3\u{a0}000 plików"),
        ("sv", 3_000, "3\u{a0}000 filer"),
        ("cs", 3_000, "3\u{a0}000 souborů"),
        ("nl", 3_000, "3.000 bestanden"),
        ("pt-PT", 3_000, "3000 ficheiros"),
        ("pt-PT", 30_000, "30\u{a0}000 ficheiros"),
        ("uk", 3_000, "3\u{a0}000 файлів"),
    ] {
        assert_eq!(count_in(loc, "files", n), exp);
    }
    assert_eq!(decimal_in("de", 1_234_567.3, 1), "1.234.567,3");
    assert_eq!(decimal_in("sv", 1_234_567.3, 1), "1\u{a0}234\u{a0}567,3");
    assert_eq!(percent_in("fr", 100), "100\u{202f}%");
    assert_eq!(percent_in("de", 7), "7\u{a0}%");
    assert_eq!(percent_in("sv", 42), "42\u{a0}%");
    assert_eq!(percent_in("cs", 42), "42\u{a0}%");
    assert_eq!(percent_in("uk", 42), "42%");
    assert_eq!(percent_in("tr", 42), "%42");

    for (loc, s, exp) in [
        ("en", 0, "0s"),
        ("en", 125, "2m 5s"),
        ("en", 3_725, "1h 2m"),
        ("de", 2, "2 s"),
        ("ru", 125, "2 мин 5 с"),
        ("ja", 3_725, "1時間2分"),
        ("zh-CN", 125, "2分5秒"),
        ("hu", 125, "2 p 5 mp"),
        ("tr", 125, "2 dk 5 sn"),
        ("sv", 125, "2 min 5 s"),
        ("nl", 3_725, "1 u 2 min"),
        ("uk", 125, "2 хв 5 с"),
    ] {
        assert_eq!(duration_in(loc, s), exp);
    }
}
