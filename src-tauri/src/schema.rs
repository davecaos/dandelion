diesel::table! {
    torrents (info_hash) {
        info_hash -> Text,
        name -> Text,
        torrent_file -> Binary,
        total_bytes -> BigInt,
        paused -> Bool,
        added_at -> BigInt,
        position -> BigInt,
        folder -> Nullable<Text>,
    }
}

diesel::table! {
    torrent_settings (info_hash) {
        info_hash -> Text,
        settings -> Text,
    }
}

diesel::table! {
    app_settings (id) {
        id -> Integer,
        settings -> Text,
    }
}
