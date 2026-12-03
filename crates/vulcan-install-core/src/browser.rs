//! Same-version installation of the signed, separately packaged browser directory.
//! 安装当前版本签名清单中独立打包的浏览器目录。

use super::assemble::{Assembly, PreparedAssembly};
use super::index::{ComponentIndex, IndexEntry};
use super::install_root::{InstallLock, InstallRoot, UPDATES_DIR};
use super::manifest::ReleaseManifest;
use super::names::BROWSER_COMPONENT;
use super::record::InstallRecord;
use super::{FormatError, FormatResult};
use std::path::PathBuf;

/// Returns whether the requested component set adds exactly the browser to the installed set.
/// 判断目标组件集合是否仅在已安装集合上新增浏览器。
pub fn adds_only_browser<'a>(
    installed: impl IntoIterator<Item = &'a super::names::ComponentName>,
    requested: impl IntoIterator<Item = &'a super::names::ComponentName>,
) -> bool {
    let mut expected: std::collections::BTreeSet<_> =
        installed.into_iter().map(|name| name.as_str()).collect();
    expected.insert(BROWSER_COMPONENT)
        && expected == requested.into_iter().map(|name| name.as_str()).collect()
}

/// Stages only browser files on the installation volume and holds the writer lock until publication.
/// 仅在安装卷上暂存浏览器文件，持有写锁直到发布完成。
pub struct BrowserInstallation<'a> {
    // Installation record before publication and its owning version directory.
    // 发布前的安装记录及其所属版本目录。
    record: InstallRecord,
    version_dir: PathBuf,
    // Durable rollback path is private to the updater, outside the signed version directory.
    // 持久回退路径属于更新器，位于签名版本目录之外。
    backup: PathBuf,
    // Same-volume temporary root allows ordinary verified assembly without touching the live browser.
    // 同卷临时根目录使标准校验组装流程无需接触正在运行的浏览器。
    scratch: InstallRoot,
    lock: &'a InstallLock,
    manifest: &'a ReleaseManifest,
}

impl<'a> BrowserInstallation<'a> {
    /// Verifies the installed identities against the signed manifest under the caller's install lock.
    /// 在调用方持有的安装锁下，按照签名清单验证已安装组件的身份，并返回暂存环境。
    pub fn new(
        root: &InstallRoot,
        lock: &'a InstallLock,
        manifest: &'a ReleaseManifest,
    ) -> FormatResult<Self> {
        let version_dir = root.version_dir(&manifest.version);
        let record = InstallRecord::read(&version_dir)?;
        if record.version != manifest.version
            || record.platform != manifest.platform
            || record.install_epoch != manifest.install_epoch
            || record.components.iter().any(|(name, digest)| {
                manifest
                    .components
                    .get(name)
                    .is_none_or(|item| item.index != *digest)
            })
        {
            return Err(FormatError::invalid(
                "browser installation",
                "installed components do not match the signed release",
            ));
        }
        // A single version-specific work area bounds disk use across interrupted reinstall attempts.
        // 每个版本只使用一个工作目录，防止中断重试产生多个浏览器副本。
        let scratch = InstallRoot::new(
            root.path()
                .join(UPDATES_DIR)
                .join(format!("{}.browser-install", manifest.version)),
        );
        if scratch
            .path()
            .try_exists()
            .map_err(|e| FormatError::io("checking browser staging", e))?
        {
            std::fs::remove_dir_all(scratch.path())
                .map_err(|e| FormatError::io("clearing browser staging", e))?;
        }
        Ok(Self {
            record,
            version_dir,
            backup: root
                .path()
                .join(UPDATES_DIR)
                .join(format!("{}.browser-previous", manifest.version)),
            scratch,
            lock,
            manifest,
        })
    }

    /// Plans a complete fresh download from the verified browser index, restricted to its own directory.
    /// 根据已校验的浏览器索引安排全新下载，仅允许组件自身目录中的文件。
    pub fn prepare(&self, index: ComponentIndex) -> FormatResult<PreparedAssembly<'_>> {
        if index.component.as_str() != BROWSER_COMPONENT
            || !index
                .entries
                .iter()
                .any(|entry| matches!(entry, IndexEntry::File { .. }))
            || index.entries.iter().any(|entry| {
                let path = entry.path();
                path.segments().next() != Some(BROWSER_COMPONENT)
                    || (path.as_str() == BROWSER_COMPONENT
                        && !matches!(entry, IndexEntry::Directory { .. }))
            })
        {
            return Err(FormatError::invalid(
                "browser installation",
                "expected a nonempty browser component confined to its directory",
            ));
        }
        // Unix browser frameworks use relative links; no link in the staged component may escape its subtree.
        // Unix 浏览器框架使用相对链接，暂存组件的链接目标必须留在自身目录内。
        for entry in &index.entries {
            if let IndexEntry::Symlink { path, target } = entry {
                let (_, relative) = path.as_str().split_once('/').ok_or_else(|| {
                    FormatError::invalid(
                        "browser installation",
                        "the component root cannot be a symlink",
                    )
                })?;
                super::path::RelativePath::new(relative)?.check_symlink_target(target)?;
            }
        }
        if !self.record.components.contains_key(&index.component)
            && self.record.entries.iter().any(|entry| {
                entry.path().segments().next().is_some_and(|root| {
                    root == BROWSER_COMPONENT
                        || (self.manifest.platform.has_case_insensitive_paths()
                            && root.eq_ignore_ascii_case(BROWSER_COMPONENT))
                })
            })
        {
            return Err(FormatError::invalid(
                "browser installation",
                "the browser directory is owned by another installed component",
            ));
        }
        Assembly::new(&self.scratch, self.lock, self.manifest, vec![index])?.prepare()
    }

    /// Publishes the assembled browser, preserving other components and restoring the old tree on failure.
    /// 发布已组装的浏览器，保留其他组件；提交失败时恢复旧目录。
    pub fn commit(mut self) -> FormatResult<()> {
        let staged = self.scratch.version_dir(&self.manifest.version);
        let added = InstallRecord::read(&staged)?;
        self.record.components.extend(added.components);
        self.record
            .entries
            .retain(|entry| entry.path().segments().next() != Some(BROWSER_COMPONENT));
        self.record.entries.extend(added.entries);
        self.record.entries.sort_by(|a, b| a.path().cmp(b.path()));

        let live = self.version_dir.join(BROWSER_COMPONENT);
        let backup = &self.backup;
        let incoming = staged.join(BROWSER_COMPONENT);
        let io = |err| FormatError::io("publishing the browser directory", err);
        // A stopped process may have moved the previous directory aside before publishing its replacement.
        // 进程中断时可能只移走了旧目录，先恢复到可重试状态。
        if backup.try_exists().map_err(io)? {
            if !live.try_exists().map_err(io)? {
                std::fs::rename(backup, &live).map_err(io)?;
            } else {
                std::fs::remove_dir_all(backup).map_err(io)?;
            }
        }
        let displaced = live.try_exists().map_err(io)?;
        if displaced {
            std::fs::rename(&live, backup).map_err(io)?;
        }
        if let Err(error) = std::fs::rename(&incoming, &live) {
            if displaced {
                std::fs::rename(backup, &live).map_err(io)?;
            }
            return Err(io(error));
        }
        if let Err(error) = self.record.write(&self.version_dir) {
            std::fs::rename(&live, &incoming).map_err(io)?;
            if displaced {
                std::fs::rename(backup, &live).map_err(io)?;
            }
            return Err(error);
        }
        if displaced {
            let _ = std::fs::remove_dir_all(backup);
        }
        Ok(())
    }
}

impl Drop for BrowserInstallation<'_> {
    /// Drops only the private staging tree; interrupted processes clean it on the next explicit attempt.
    /// 仅清理私有暂存目录；进程异常终止时，下次显式安装会清理该目录。
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.scratch.path());
    }
}
