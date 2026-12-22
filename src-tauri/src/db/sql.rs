//! SQL を組み立てるときの共通の部品

/// フォルダの下のパスに合う LIKE のパターンの先頭 (区切りは `/` にそろえ、末尾の `/` は外す)。
/// `format!("{}/%", escape_like_dir(dir))` のように使う (`ESCAPE '!'` と組で使う)
pub(crate) fn escape_like_dir(dir: &str) -> String {
    escape_like(dir.replace('\\', "/").trim_end_matches('/'))
}

/// LIKE の `%` `_` を文字そのものとして扱うようにエスケープする (`ESCAPE '!'` と組で使う)
pub(crate) fn escape_like(s: &str) -> String {
    s.replace('!', "!!").replace('%', "!%").replace('_', "!_")
}
