mod common;

use std::path::Path;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use common::{clone_on_feat_with_develop, gh_stub, TestRepo};
use wtboard_core::git::base::BaseSource;
use wtboard_core::store::viewed::ViewedStore;
use wtboard_core::session::{Event, EventKind, SessionDir};
use wtboard_core::watch::{spawn_sessions_watcher, spawn_watcher, spawn_watcher_with, WatchHandle};
use wtboard_core::worktree::{ChangeScope, ViewedState, Worktree, WorktreeChanged};

fn start(path: &Path) -> (WatchHandle, mpsc::Receiver<WorktreeChanged>) {
    let wt = Worktree::open(path, Some("main".into())).unwrap();
    let (tx, rx) = mpsc::channel();
    let handle = spawn_watcher(wt, Duration::from_secs(30), Arc::new(move |ev| {
        let _ = tx.send(ev);
    }))
    .unwrap();
    std::thread::sleep(Duration::from_millis(300)); // FSEvents stream 시작 대기
    (handle, rx)
}

#[test]
fn file_edit_reaches_emit_within_one_second() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "feat"]);
    let (_h, rx) = start(repo.path());

    let started = Instant::now();
    repo.write("README.md", "hello\nchanged\n");
    let ev = rx.recv_timeout(Duration::from_secs(3)).expect("no event");
    let elapsed = started.elapsed();

    assert_eq!((ev.scope, ev.changed_paths), (ChangeScope::File, vec!["README.md".to_string()]));
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
}

#[test]
fn excluded_and_gitignored_paths_stay_silent() {
    let repo = TestRepo::new();
    repo.write(".gitignore", "dist/\n");
    repo.commit_all("ignore");
    repo.git(&["checkout", "-q", "-b", "feat"]);
    let (_h, rx) = start(repo.path());

    repo.write("node_modules/pkg/index.js", "x\n");
    repo.write("dist/bundle.js", "x\n");
    assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err());
}

/// 감시를 시작할 때 worktree 안의 파일을 읽지 않는다. gitignore된 symlink가 레포 밖의 큰 폴더를 가리키면
/// 앱이 "불러오는 중…"에서 멈췄다. 폴더마다 다음 폴더로 가는 symlink를 2개 두어, 따라가면 경로가 2^18개를 넘는다
#[test]
fn start_does_not_walk_symlinked_folders() {
    let repo = TestRepo::new();
    repo.write(".gitignore", ".claude\n");
    repo.commit_all("ignore");
    let outside = tempfile::tempdir().unwrap();
    let level = |i: usize| outside.path().join(format!("d{i}"));
    for i in 0..=18 {
        std::fs::create_dir(level(i)).unwrap();
    }
    for i in 0..18 {
        for name in ["a", "b"] {
            std::os::unix::fs::symlink(level(i + 1), level(i).join(name)).unwrap();
        }
    }
    std::fs::create_dir(repo.path().join(".claude")).unwrap();
    std::os::unix::fs::symlink(level(0), repo.path().join(".claude/work")).unwrap();
    let wt = Worktree::open(repo.path(), Some("main".into())).unwrap();

    let started = Instant::now();
    let _h = spawn_watcher(wt, Duration::from_secs(30), Arc::new(|_| {})).unwrap();
    let elapsed = started.elapsed();
    // walk하면 약 40초, 하지 않으면 0.2초(test가 동시에 돌면 FSEvents 시작이 밀려 2초 가까이)다
    assert!(elapsed < Duration::from_secs(10), "took {elapsed:?}");
}

/// `count`개의 경로가 모일 때까지 event를 받는다. 한 동작이 event 여러 개로 나뉘어 올 수 있다
fn changed_paths(rx: &mpsc::Receiver<WorktreeChanged>, count: usize) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    while paths.len() < count {
        let ev = rx.recv_timeout(Duration::from_secs(3)).unwrap_or_else(|_| panic!("only got {paths:?}"));
        paths.extend(ev.changed_paths);
        paths.sort();
        paths.dedup();
    }
    paths
}

#[test]
fn rename_reports_old_and_new_path() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "feat"]);
    let (_h, rx) = start(repo.path());

    std::fs::rename(repo.path().join("README.md"), repo.path().join("moved.md")).unwrap();
    assert_eq!(changed_paths(&rx, 2), vec!["README.md".to_string(), "moved.md".to_string()]);
}

/// editor의 atomic save: 임시 파일에 쓰고 원래 파일 위로 rename한다
#[test]
fn atomic_save_is_detected() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "feat"]);
    let (_h, rx) = start(repo.path());

    repo.write("README.md.tmp", "hello\nsaved\n");
    std::fs::rename(repo.path().join("README.md.tmp"), repo.path().join("README.md")).unwrap();
    assert!(changed_paths(&rx, 1).contains(&"README.md".to_string()));
}

#[test]
fn linked_worktree_edit_is_detected() {
    let repo = TestRepo::new();
    let wt_path = repo.path().parent().unwrap().join("wt");
    repo.git(&["worktree", "add", "-q", "-b", "feat", wt_path.to_str().unwrap()]);
    let (_h, rx) = start(&wt_path);

    std::fs::write(wt_path.join("new.txt"), "n\n").unwrap();
    let ev = rx.recv_timeout(Duration::from_secs(3)).expect("no event");
    assert_eq!(ev.changed_paths, vec!["new.txt".to_string()]);
}

#[test]
fn pr_base_lookup_runs_in_background_after_start() {
    let (_up, clone) = clone_on_feat_with_develop();
    let (_d, gh) = gh_stub("develop");
    let wt = Worktree::open_with(clone.path(), None, gh, Arc::new(ViewedStore::in_memory())).unwrap();
    let (tx, rx) = mpsc::channel();
    let _h = spawn_watcher(wt.clone(), Duration::from_secs(30), Arc::new(move |ev| {
        let _ = tx.send(ev);
    }))
    .unwrap();
    let ev = rx.recv_timeout(Duration::from_secs(3)).expect("no base event");
    assert_eq!(ev.scope, ChangeScope::Base);
    assert_eq!(wt.summary().base_source, BaseSource::Pr);
}

#[test]
fn deleted_worktree_folder_calls_on_gone() {
    let repo = TestRepo::new();
    let wt_path = repo.path().parent().unwrap().join("wt");
    repo.git(&["worktree", "add", "-q", "-b", "feat", wt_path.to_str().unwrap()]);
    let wt = Worktree::open(&wt_path, Some("main".into())).unwrap();
    let (tx, rx) = mpsc::channel::<()>();
    let _h = spawn_watcher_with(wt, Duration::from_secs(30), Arc::new(|_| {}), Arc::new(move || {
        let _ = tx.send(());
    }))
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));

    std::fs::remove_dir_all(&wt_path).unwrap();
    rx.recv_timeout(Duration::from_secs(3)).expect("on_gone not called");
}

#[test]
fn edit_to_checked_file_flips_to_changed_within_one_second() {
    let repo = TestRepo::new();
    repo.git(&["checkout", "-q", "-b", "feat"]);
    repo.write("README.md", "hello\nchanged\n");
    let wt = Worktree::open(repo.path(), Some("main".into())).unwrap();
    wt.set_viewed("README.md", true, None).unwrap();
    let (tx, rx) = mpsc::channel();
    let _h = spawn_watcher(wt.clone(), Duration::from_secs(30), Arc::new(move |ev| {
        let _ = tx.send(ev);
    }))
    .unwrap();
    std::thread::sleep(Duration::from_millis(300)); // FSEvents stream 시작 대기

    let started = Instant::now();
    repo.write("README.md", "hello\nedited again\n"); // +/- 수는 같고 내용만 다르다
    let ev = rx.recv_timeout(Duration::from_secs(3)).expect("no event");
    let elapsed = started.elapsed();

    assert_eq!((ev.scope, ev.changed_paths), (ChangeScope::File, vec!["README.md".to_string()]));
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
    let entry = wt.entries().into_iter().find(|e| e.file.path == "README.md").expect("README.md in list");
    assert_eq!(entry.viewed, ViewedState::Changed);
}

#[test]
fn session_write_reaches_callback_within_one_second() {
    let data = tempfile::tempdir().unwrap();
    let sessions = data.path().join("sessions");
    let (tx, rx) = mpsc::channel();
    let _h = spawn_sessions_watcher(&sessions, Arc::new(move |ids| {
        let _ = tx.send(ids);
    }))
    .unwrap();
    // 없던 폴더는 0700으로 만든다 (세션 기록에는 사용자 파일의 원본이 들어간다)
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&sessions).unwrap().permissions().mode() & 0o777, 0o700);
    std::thread::sleep(Duration::from_millis(300)); // FSEvents stream 시작 대기

    let started = Instant::now();
    let dir = SessionDir::open(data.path(), "s1").unwrap();
    let ev = Event { t: 1, turn: 1, kind: EventKind::Edit, tool: None, paths: vec!["/tmp/a.txt".into()], agent_id: None };
    dir.append_event(&ev).unwrap();
    dir.append_event(&ev).unwrap();
    let ids = rx.recv_timeout(Duration::from_secs(3)).expect("no callback");
    let elapsed = started.elapsed();

    assert_eq!(ids, vec!["s1".to_string()]);
    assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
}

#[test]
fn writes_to_two_sessions_arrive_together_without_duplicates() {
    let data = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let _h = spawn_sessions_watcher(&data.path().join("sessions"), Arc::new(move |ids| {
        let _ = tx.send(ids);
    }))
    .unwrap();
    std::thread::sleep(Duration::from_millis(300)); // FSEvents stream 시작 대기

    let ev = Event { t: 1, turn: 1, kind: EventKind::Edit, tool: None, paths: vec!["/tmp/a.txt".into()], agent_id: None };
    for id in ["s2", "s1", "s2"] {
        SessionDir::open(data.path(), id).unwrap().append_event(&ev).unwrap();
    }
    let mut calls = vec![rx.recv_timeout(Duration::from_secs(3)).expect("no callback")];
    while let Ok(more) = rx.recv_timeout(Duration::from_millis(600)) {
        calls.push(more);
    }
    let mut seen: Vec<String> = Vec::new();
    for ids in calls {
        let mut unique = ids.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "duplicate ids in one call: {ids:?}");
        seen.extend(ids);
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen, vec!["s1".to_string(), "s2".to_string()]);
}
