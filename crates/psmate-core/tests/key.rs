//! project_root 与 service_key 的测试。文件操作只落在临时目录里。

mod common;

use std::fs;

use common::TempDir;
use psmate_core::key::{project_root, service_key};

#[test]
fn project_root_accepts_git_dir_and_git_file() {
    let tmp = TempDir::new("gitdir");
    // a/b/c 往上找：a/.git 是目录 ⇒ 根是 a
    let a = tmp.path().join("a");
    let c = a.join("b").join("c");
    fs::create_dir_all(a.join(".git")).expect("创建临时目录失败");
    assert_eq!(project_root(&c), Some(a));

    // worktree 的 .git 是文件也算
    let w = tmp.path().join("w");
    let deep = w.join("x").join("y");
    fs::create_dir_all(&deep).expect("创建临时目录失败");
    fs::write(w.join(".git"), "gitdir: /elsewhere\n").expect("写临时文件失败");
    assert_eq!(project_root(&deep), Some(w));
}

#[test]
fn project_root_none_without_git() {
    let tmp = TempDir::new("nogit");
    let deep = tmp.path().join("p").join("q");
    fs::create_dir_all(&deep).expect("创建临时目录失败");
    assert_eq!(project_root(&deep), None);
}

#[test]
fn key_depends_on_root_and_name_only() {
    let root_a = std::path::Path::new("/tmp/psmate-test-alpha");
    let root_b = std::path::Path::new("/tmp/psmate-test-beta");
    // 同根同名 ⇒ 同键
    assert_eq!(
        service_key(root_a, "ruoyi-admin"),
        service_key(root_a, "ruoyi-admin")
    );
    // 不同根同名 ⇒ 不同键（两个项目各有 ruoyi-admin 时靠键区分）
    assert_ne!(
        service_key(root_a, "ruoyi-admin"),
        service_key(root_b, "ruoyi-admin")
    );
    // 同根不同名 ⇒ 不同键
    assert_ne!(
        service_key(root_a, "ruoyi-admin"),
        service_key(root_a, "vite-dev")
    );
    // 8 位小写十六进制字符
    let key = service_key(root_a, "ruoyi-admin");
    assert_eq!(key.len(), 8);
    assert!(
        key.chars()
            .all(|ch| ch.is_ascii_digit() || ('a'..='f').contains(&ch)),
        "键应为小写十六进制：{key}"
    );
}
