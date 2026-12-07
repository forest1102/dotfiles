//! `git status --porcelain -z`（v1）の出力。レコードは NUL で区切られ、パスに引用符もエスケープも付かない。

use anodized::spec;

/// remove のエラーと status-check で見せる変更ファイルの最大の件数。
const MAX_FILES: usize = 10;

/// 変更ファイルのうち、見せる分（先頭から `MAX_FILES` 件まで）。
#[spec(
    ensures: |out| out.len() == files.len().min(MAX_FILES) && files.starts_with(out),
)]
pub fn shown_files(files: &[String]) -> &[String] {
    &files[..files.len().min(MAX_FILES)]
}

/// 変更されたファイルのパス。1 レコードは `XY <path>`。リネームとコピー（X か Y が `R` か `C`）は、
/// `XY <新しいパス>` のあとに古いパスだけのレコードが続くので、新しいパスだけを返し、古いパスは数えない。
#[spec(
    ensures: |ref out| [
        out.iter().all(|path| !path.contains('\0') && !path.is_empty()),
        out.len() <= text.split('\0').filter(|record| !record.is_empty()).count(),
    ].iter().all(|holds| *holds),
)]
pub fn parse_porcelain_z(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        let Some(path) = record.get(3..).filter(|path| !path.is_empty()) else { continue };
        if record.as_bytes()[..2].iter().any(|status| matches!(status, b'R' | b'C')) {
            records.next();
        }
        paths.push(path.to_string());
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_rename_is_its_new_path_and_paths_are_not_quoted() {
        let text = "R  c d.txt\0a b.txt\0?? dd/\0 M 日本語.txt\0?? say \"hi\".txt\0";

        assert_eq!(parse_porcelain_z(text), ["c d.txt", "dd/", "日本語.txt", "say \"hi\".txt"]);
    }

    #[test]
    fn a_copy_and_a_rename_in_the_worktree_also_skip_the_old_path() {
        assert_eq!(parse_porcelain_z("C  b.txt\0a.txt\0 R d.txt\0c.txt\0"), ["b.txt", "d.txt"]);
    }

    #[test]
    fn at_most_ten_files_are_shown_from_the_start() {
        let files: Vec<String> = (0..12).map(|n| n.to_string()).collect();

        assert_eq!(shown_files(&files), &files[..10]);
        assert_eq!(shown_files(&files[..3]), &files[..3]);
        assert!(shown_files(&[]).is_empty());
    }

    #[test]
    fn nothing_changed_is_no_paths() {
        assert_eq!(parse_porcelain_z(""), Vec::<String>::new());
    }

    fn path() -> impl Strategy<Value = String> {
        "[a-z日本 \"\\\\./-]{1,12}"
    }

    proptest! {
        #[test]
        fn each_change_is_one_path_without_nul(changes in proptest::collection::vec((prop_oneof![Just("??"), Just(" M"), Just("A "), Just("R "), Just(" C"), Just("D ")], path(), path()), 0..6)) {
            let text: String = changes
                .iter()
                .map(|(xy, new, old)| if xy.contains(['R', 'C']) { format!("{xy} {new}\0{old}\0") } else { format!("{xy} {new}\0") })
                .collect();

            let paths = parse_porcelain_z(&text);

            prop_assert_eq!(paths, changes.iter().map(|(_, new, _)| new.clone()).collect::<Vec<_>>());
        }
    }
}
