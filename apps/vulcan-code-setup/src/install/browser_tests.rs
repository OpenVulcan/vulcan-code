//! Same-version optional browser installation through the setup execution path.
//! 验证安装器执行路径中的同版本可选浏览器补装。

use super::*;

/// Smoke-test the same-version installer branch with a real HTTP pack and an isolated install root.
/// 使用真实 HTTP 组件包和隔离安装目录验证同版本安装器分支。
#[test]
fn same_version_browser_addition_updates_the_running_installation() {
    use std::io::{BufRead, BufReader, Write};
    use vulcan_install_core::Sha256Digest;
    use vulcan_install_core::assemble::DirectoryPackSource;
    use vulcan_install_core::index::IndexEntry;
    use vulcan_install_core::layout::pack_key;
    use vulcan_install_core::manifest::ComponentRef;
    use vulcan_install_core::names::{PRODUCT, SCHEMA_VERSION};
    use vulcan_install_core::pack::PackBuilder;
    use vulcan_install_core::path::RelativePath;

    // Both installation and release objects live in an isolated disposable directory.
    // 安装目录和发布对象均置于隔离的临时目录。
    let temporary = tempfile::tempdir().unwrap();
    let root = InstallRoot::new(temporary.path().join("install"));
    let objects = temporary.path().join("objects");
    let lock = root.lock().unwrap();
    let version = "1.0.0".parse::<ReleaseVersion>().unwrap();
    let platform = Platform::current().unwrap();
    let content = b"browser entry";
    let digest = Sha256Digest::of(content);
    let mut pack = PackBuilder::new(&objects, Default::default());
    pack.add(content).unwrap();
    let frame = pack.finish().unwrap().locations[&digest];
    let browser = ComponentName::new(BROWSER_COMPONENT).unwrap();
    let core = ComponentName::new("core").unwrap();
    let old = ComponentIndex::new(
        core.clone(),
        vec![IndexEntry::Directory {
            path: RelativePath::new("base").unwrap(),
        }],
    )
    .unwrap();
    let new = ComponentIndex::new(
        browser.clone(),
        vec![IndexEntry::file(
            RelativePath::new("browser/main.js").unwrap(),
            0o644,
            content.len() as u64,
            digest,
            frame,
        )],
    )
    .unwrap();
    let manifest = ReleaseManifest {
        schema: SCHEMA_VERSION,
        product: PRODUCT.into(),
        platform,
        version: version.clone(),
        install_epoch: 1,
        released_at: "2026-12-01T00:00:00Z".into(),
        notes: None,
        previous_version: None,
        downloads: vec![],
        min_setup_version: None,
        inno_update: None,
        key_id: "test".into(),
        components: [&old, &new]
            .into_iter()
            .map(|idx| {
                (
                    idx.component.clone(),
                    ComponentRef {
                        index: idx.to_object().unwrap().0,
                        size: idx.installed_size(),
                        fingerprint: None,
                    },
                )
            })
            .collect(),
    };
    Assembly::new(&root, &lock, &manifest, vec![old.clone()])
        .unwrap()
        .prepare()
        .unwrap()
        .complete(&mut DirectoryPackSource::new(&objects))
        .unwrap();
    root.switch_to(&lock, &version).unwrap();
    // Serve exactly the compressed browser frame requested by the installer.
    // 仅返回安装器请求的浏览器压缩帧。
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let bytes = std::fs::read(objects.join(pack_key(frame.pack))).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for line in BufReader::new(&mut stream).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        write!(stream,"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()-1,bytes.len(),bytes.len()).unwrap();
        stream.write_all(&bytes).unwrap();
    });
    let review = Review {
        platform,
        action: Action::AddBrowser,
        version: version.to_string(),
        channel: Channel::Stable,
        components: vec![core, browser.clone()],
        directory: root.path().to_owned(),
        download: 0,
        installed_size: None,
        locations: vec![],
        port_range: None,
    };
    let mut source = Downloader::new(vec![origin], "setup-loopback").unwrap();
    let switched = assemble(
        &root,
        &lock,
        Work::Assemble {
            manifest: Box::new(manifest),
            indexes: vec![old, new],
        },
        &version,
        review,
        &Plain::new(true),
        &mut source,
        &AtomicBool::new(false),
    )
    .unwrap();
    server.join().unwrap();
    assert!(!switched);
    assert_eq!(root.current_version().unwrap(), Some(version.clone()));
    assert_eq!(
        std::fs::read(root.version_dir(&version).join("browser/main.js")).unwrap(),
        content
    );
    assert!(
        root::installed_components(&root, &version)
            .unwrap()
            .contains(&browser)
    );
    // Later setup runs must observe the component even when setup's older saved option was empty.
    // 安装器旧设置未选装时，后续运行也必须识别当前版本记录中的组件。
    let state = crate::state::tests::plain_state();
    assert!(state.with.is_empty());
    let recorded = recorded_choices(root.path(), &Ownership::Owned(state))
        .unwrap()
        .unwrap();
    assert!(recorded.with.contains(&browser));
}
