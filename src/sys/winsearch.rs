//! Files everywhere Windows keeps an index: beside the user's folders, whose names Hull has itself (`index`), every folder and
//! disk set in Windows' "Searching Windows". Hull reads nothing from the disks for it; Windows' index answers. A place that is not indexed has no
//! answer, and says so at once.
//!
//! A question takes some tens of milliseconds: worker threads only.

use windows::Storage::Search::{CommonFileQuery, FolderDepth, IndexerOption, QueryOptions};
use windows::Storage::StorageFolder;
use windows::core::HSTRING;

use super::apps::{Entry, Target};

/// What was typed as a question to the index: each word begins a word of the name. None: nothing that can be asked. Pure.
fn question(q: &str) -> Option<String> {
    let words: Vec<String> = q.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(|w| format!("System.FileName:\"{w}*\"")).collect();
    (!words.is_empty()).then(|| words.join(" AND "))
}

/// Folders whose files are programs' own. Pure.
fn of_no_use(path: &str) -> bool {
    let p = path.to_lowercase();
    ["\\appdata\\", "\\windows\\", "\\programdata\\", "\\$recycle.bin\\", "\\node_modules\\", "\\.git\\", "\\start menu\\"].iter().any(|x| p.contains(x))
}

fn on_disk(root: &str, ask: &str, most: u32) -> windows::core::Result<Vec<String>> {
    let o = QueryOptions::CreateCommonFileQuery(CommonFileQuery::DefaultQuery, None)?;
    o.SetFolderDepth(FolderDepth::Deep)?;
    o.SetIndexerOption(IndexerOption::OnlyUseIndexer)?;
    o.SetApplicationSearchFilter(&HSTRING::from(ask))?;
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(root))?.join()?;
    let files = folder.CreateFileQueryWithOptions(&o)?.GetFilesAsync(0, most)?.join()?;
    Ok(files.into_iter().filter_map(|f| f.Path().ok()).map(|p| p.to_string_lossy()).collect())
}

/// Files whose names have every word of `q`, at most `most` of them, on every disk inside the PC.
pub fn search(q: &str, most: usize) -> Vec<Entry> {
    let Some(ask) = question(q) else { return Vec::new() };
    let mut out: Vec<Entry> = Vec::new();
    for d in super::load::disks() {
        let Ok(paths) = on_disk(&format!("{}:\\", d.letter), &ask, 60) else { continue };
        out.extend(paths.into_iter().filter(|p| !p.is_empty() && !of_no_use(p)).map(|p| Entry { name: crate::util::file_name(&p).to_string(), target: Target::Path(p), is_app: false, link: None }));
        if out.len() >= most {
            break;
        }
    }
    out.truncate(most);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_have_only_words_in_them() {
        assert_eq!(question("tax 2025.pdf").as_deref(), Some("System.FileName:\"tax*\" AND System.FileName:\"2025*\" AND System.FileName:\"pdf*\""));
        assert_eq!(question("a\" OR b").as_deref(), Some("System.FileName:\"a*\" AND System.FileName:\"OR*\" AND System.FileName:\"b*\""), "nothing gets out of its quotes");
        assert_eq!(question(" .. "), None);
    }

    #[test]
    fn programs_files_are_left_out() {
        assert!(of_no_use(r"C:\Users\x\AppData\Local\a.txt") && of_no_use(r"D:\code\node_modules\b\c.js"));
        assert!(!of_no_use(r"D:\Photos\Windows.jpg"));
    }
}
