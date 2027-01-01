//! 从已加载的目录生成列表行。浏览和筛选共用目录缓存与文件索引，不访问磁盘。

use crate::model::FileEntry;
use otter_ffmpeg::media::DirListing;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub(super) struct DirectoryRow<'a> {
    pub path: &'a Path,
    pub depth: usize,
    pub open: bool,
    pub product: bool,
    /// 浏览时统计直接子文件，尚未加载时为空；筛选时统计整棵子树中的匹配项。
    pub count: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum TreeRow<'a> {
    Dir(DirectoryRow<'a>),
    File { index: usize, depth: usize },
}

struct FileTree<'a> {
    listings: &'a HashMap<PathBuf, DirListing>,
    expanded: &'a HashSet<PathBuf>,
    output_dir: PathBuf,
    show_products: bool,
    indices: HashMap<&'a Path, usize>,
    matches: Option<HashMap<&'a Path, usize>>,
}

pub(super) fn tree_rows<'a>(
    root: &Path,
    listings: &'a HashMap<PathBuf, DirListing>,
    expanded: &'a HashSet<PathBuf>,
    files: &'a [FileEntry],
    query: &str,
    show_products: bool,
) -> Vec<TreeRow<'a>> {
    let query = query.trim().to_lowercase();
    let mut indices = HashMap::with_capacity(files.len());
    let mut matches = (!query.is_empty()).then(HashMap::new);
    for (index, file) in files.iter().enumerate() {
        if file.product && !show_products {
            continue;
        }
        if let Some(counts) = &mut matches {
            if !file.name.to_lowercase().contains(&query) {
                continue;
            }
            for dir in file.path.ancestors().skip(1).take_while(|&dir| dir != root) {
                *counts.entry(dir).or_default() += 1;
            }
        }
        indices.insert(file.path.as_path(), index);
    }

    let tree = FileTree {
        listings,
        expanded,
        output_dir: root.join("result"),
        show_products,
        indices,
        matches,
    };
    let mut rows = Vec::new();
    tree.walk(root, 0, &mut rows);
    rows
}

impl<'a> FileTree<'a> {
    fn walk(&self, dir: &Path, depth: usize, rows: &mut Vec<TreeRow<'a>>) {
        let Some(listing) = self.listings.get(dir) else {
            return;
        };
        if let Some(matches) = &self.matches {
            // 筛选时按路径排列，临时展开命中的分支，保留浏览时的展开状态。
            let mut dirs: Vec<_> = listing
                .dirs
                .iter()
                .filter_map(|path| matches.get(path.as_path()).map(|&count| (path, count)))
                .collect();
            dirs.sort_unstable();
            for (path, count) in dirs {
                self.push_dir(rows, path, depth, true, Some(count));
            }
        } else {
            for path in &listing.dirs {
                if !self.show_products && path == &self.output_dir {
                    continue;
                }
                let count = self.listings.get(path).map(|dir| dir.files.len());
                self.push_dir(rows, path, depth, self.expanded.contains(path), count);
            }
        }
        for path in &listing.files {
            if let Some(&index) = self.indices.get(path.as_path()) {
                rows.push(TreeRow::File { index, depth });
            }
        }
    }

    fn push_dir(
        &self,
        rows: &mut Vec<TreeRow<'a>>,
        path: &'a Path,
        depth: usize,
        open: bool,
        count: Option<usize>,
    ) {
        rows.push(TreeRow::Dir(DirectoryRow {
            path,
            depth,
            open,
            product: path == self.output_dir,
            count,
        }));
        if open {
            self.walk(path, depth + 1, rows);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(root: &Path, rel: &str) -> FileEntry {
        FileEntry::from_path(&root.join(rel), &root.join("result"))
    }

    #[test]
    fn filtering_opens_only_matching_branches_and_counts_descendants() {
        let root = PathBuf::from("/workspace");
        let clips = root.join("clips");
        let nested = clips.join("nested");
        let output = root.join("result");
        let files = [
            entry(&root, "a.mp4"),
            entry(&root, "clips/b.mp4"),
            entry(&root, "clips/nested/c.mp4"),
            entry(&root, "result/out.mp4"),
        ];
        let listings = HashMap::from([
            (
                root.clone(),
                DirListing {
                    dirs: vec![clips.clone(), output.clone()],
                    files: vec![files[0].path.clone()],
                },
            ),
            (
                clips.clone(),
                DirListing {
                    dirs: vec![nested.clone()],
                    files: vec![files[1].path.clone()],
                },
            ),
            (
                nested,
                DirListing {
                    dirs: vec![],
                    files: vec![files[2].path.clone()],
                },
            ),
            (
                output,
                DirListing {
                    dirs: vec![],
                    files: vec![files[3].path.clone()],
                },
            ),
        ]);
        let expanded = HashSet::new();
        let rows = tree_rows(&root, &listings, &expanded, &files, " MP4 ", false);
        assert!(matches!(
            rows.as_slice(),
            [
                TreeRow::Dir(DirectoryRow {
                    depth: 0,
                    open: true,
                    count: Some(2),
                    ..
                }),
                TreeRow::Dir(DirectoryRow {
                    depth: 1,
                    open: true,
                    count: Some(1),
                    ..
                }),
                TreeRow::File { index: 2, depth: 2 },
                TreeRow::File { index: 1, depth: 1 },
                TreeRow::File { index: 0, depth: 0 },
            ]
        ));
        let rows = tree_rows(&root, &listings, &expanded, &files, "out", true);
        assert!(matches!(
            rows.as_slice(),
            [
                TreeRow::Dir(DirectoryRow { product: true, .. }),
                TreeRow::File { index: 3, .. },
            ]
        ));
        let rows = tree_rows(&root, &listings, &expanded, &files, "", false);
        assert!(matches!(
            rows.as_slice(),
            [
                TreeRow::Dir(DirectoryRow {
                    open: false,
                    count: Some(1),
                    ..
                }),
                TreeRow::File { index: 0, depth: 0 },
            ]
        ));
    }

    #[test]
    fn lazy_tree_only_show_rows_of_expanded_directories() {
        let root = PathBuf::from("/workspace");
        let files = vec![
            entry(&root, "a.mp4"),
            entry(&root, "clips/b.mp4"),
            entry(&root, "clips/nested/c.mp4"),
        ];
        let clips = root.join("clips");
        let nested = clips.join("nested");
        let mut listings = HashMap::new();
        listings.insert(
            root.clone(),
            DirListing {
                dirs: vec![clips.clone()],
                files: vec![files[0].path.clone()],
            },
        );

        let expanded = HashSet::new();
        let rows = tree_rows(&root, &listings, &expanded, &files, "", true);
        assert_eq!(rows.len(), 2);
        assert!(matches!(
            &rows[0],
            TreeRow::Dir(DirectoryRow { path, open: false, count: None, .. }) if *path == clips
        ));
        assert!(matches!(&rows[1], TreeRow::File { index: 0, depth: 0 }));

        listings.insert(
            clips.clone(),
            DirListing {
                dirs: vec![nested.clone()],
                files: vec![files[1].path.clone()],
            },
        );
        let mut expanded = HashSet::from([clips.clone()]);
        let rows = tree_rows(&root, &listings, &expanded, &files, "", true);
        assert!(matches!(
            &rows[0],
            TreeRow::Dir(DirectoryRow { path, open: true, count: Some(1), .. }) if *path == clips
        ));
        assert!(matches!(
            &rows[1],
            TreeRow::Dir(DirectoryRow { path, open: false, count: None, .. }) if *path == nested
        ));
        assert!(
            rows.iter()
                .any(|row| matches!(row, TreeRow::File { index: 1, depth: 1 }))
        );
        assert!(
            !rows
                .iter()
                .any(|row| matches!(row, TreeRow::File { index: 2, .. }))
        );

        listings.insert(
            nested.clone(),
            DirListing {
                dirs: Vec::new(),
                files: vec![files[2].path.clone()],
            },
        );
        expanded.insert(nested.clone());
        let rows = tree_rows(&root, &listings, &expanded, &files, "", true);
        assert!(
            rows.iter()
                .any(|row| matches!(row, TreeRow::File { index: 2, depth: 2 }))
        );
    }
}
