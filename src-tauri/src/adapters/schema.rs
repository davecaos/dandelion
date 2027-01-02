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
        link -> Nullable<Text>,
        started -> Bool,
        pieces -> Nullable<Binary>,
        file_stamps -> Nullable<Text>,
        reused -> Bool,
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

diesel::table! {
    leftovers (folder) {
        folder -> Text,
    }
}
