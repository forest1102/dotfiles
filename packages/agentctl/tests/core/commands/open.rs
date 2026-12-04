use crate::common::*;
use agentctl::core::domain::nvim::nvim_socket;
use agentctl::core::error::Kind;
use serde_json::json;

fn open(world: &World, path: &str, cwd: &std::path::Path) -> Run {
    world.run(&["open", "--path", path, "--cwd", p(cwd)])
}

#[test]
fn it_opens_the_file_at_the_line_and_column_in_the_neovim_of_its_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = world.launch(&repo, "feat");
    wt.neovim_started();
    // メインのリポジトリの Neovim も動いているが、worktree の中のファイルは worktree の Neovim で開く
    world.write(&nvim_socket(&world.socket_dir, &repo.path).unwrap(), "");
    let file = wt.path.join("src/lib.rs");
    world.write(&file, "x");

    let run = open(&world, &format!("{}:12:3", file.display()), &world.root);

    assert_eq!(world.editor.opened(), [Opened { socket: wt.socket.clone(), path: file.clone(), cursor: Some((12, 3)) }]);
    assert_eq!(run.json()["worktree"], json!(wt.path));
}

#[test]
fn a_name_that_only_looks_like_a_line_number_is_the_file_name_itself() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(&nvim_socket(&world.socket_dir, &repo.path).unwrap(), "");
    world.write(&repo.path.join(":12"), "x");

    open(&world, ":12", &repo.path).json();

    assert_eq!(
        world.editor.opened().iter().map(|opened| (opened.path.clone(), opened.cursor)).collect::<Vec<_>>(),
        [(repo.path.join(":12"), None)]
    );
}

#[test]
fn a_file_outside_any_linked_worktree_opens_in_the_main_repositorys_neovim() {
    let world = World::new();
    let repo = world.repo("repo");
    let socket = nvim_socket(&world.socket_dir, &repo.path).unwrap();
    world.write(&socket, "");

    open(&world, &format!("{}/README.md", repo.path.display()), &world.root).json();

    assert_eq!(world.editor.opened(), [Opened { socket, path: repo.path.join("README.md"), cursor: None }]);
}

#[test]
fn without_a_column_it_goes_to_the_first_column_and_without_a_line_it_just_opens() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(&nvim_socket(&world.socket_dir, &repo.path).unwrap(), "");
    let file = repo.path.join("README.md");

    open(&world, &format!("{}:7", file.display()), &world.root).json();
    open(&world, file.to_str().unwrap(), &world.root).json();

    let cursors: Vec<_> = world.editor.opened().into_iter().map(|opened| opened.cursor).collect();
    assert_eq!(cursors, [Some((7, 1)), None]);
}

#[test]
fn it_opens_paths_with_spaces_quotes_and_unicode_as_they_are() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(&nvim_socket(&world.socket_dir, &repo.path).unwrap(), "");
    let file = repo.path.join("src dir/日本語 'q' \"d\".rs");
    world.write(&file, "x");

    open(&world, &format!("{}:2:1", file.display()), &world.root).json();

    assert_eq!(world.editor.opened()[0].path, file);
}

#[test]
fn a_relative_path_is_resolved_against_cwd_and_a_new_file_in_an_existing_directory_opens() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = world.launch(&repo, "feat");
    wt.neovim_started();
    world.mkdir(&wt.path.join("src"));

    open(&world, "src/not-yet.rs:1", &wt.path).json();

    assert_eq!(world.editor.opened(), [Opened { socket: wt.socket, path: wt.path.join("src/not-yet.rs"), cursor: Some((1, 1)) }]);
}

#[test]
fn a_file_outside_any_repository_uses_the_neovim_of_cwd_and_a_tilde_means_the_home_directory() {
    let world = World::new();
    let plain = world.plain_dir("plain");
    let socket = nvim_socket(&world.socket_dir, &plain).unwrap();
    world.write(&socket, "");
    world.write(&world.home.join("notes.txt"), "x");

    open(&world, "~/notes.txt", &plain).json();

    assert_eq!(world.editor.opened(), [Opened { socket, path: world.home.join("notes.txt"), cursor: None }]);
}

#[test]
fn it_is_an_error_without_calling_neovim_when_the_worktree_has_no_neovim_socket() {
    let world = World::new();
    let repo = world.repo("repo");

    let run = open(&world, &format!("{}/README.md", repo.path.display()), &world.root);

    assert_eq!(run.kind(), Kind::Invalid);
    assert!(run.error().message.contains("Neovim"), "{}", run.error().message);
    assert!(world.editor.opened().is_empty());
}

#[test]
fn it_focuses_the_pane_whose_neovim_listens_on_the_socket() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = world.launch(&repo, "feat");
    wt.neovim_started();
    let main_socket = nvim_socket(&world.socket_dir, &repo.path).unwrap();
    let a = world.zellij.session("a");
    a.nvim(0, &repo.path, &main_socket);
    let listening = a.running(1, &wt.path, &format!("/nix/bin/nvim --listen={} .", wt.socket.display()));
    let file = wt.path.join("a.rs");
    world.write(&file, "x");

    let run = open(&world, file.to_str().unwrap(), &world.root);

    assert_eq!(world.zellij.focused(), Some(("a".to_string(), listening)));
    assert_eq!(run.json(), json!({"worktree": wt.path, "socket": wt.socket, "path": file, "focused": true}));
}

#[test]
fn it_focuses_the_pane_whose_neovim_listens_on_a_socket_under_a_directory_with_a_space() {
    let mut world = World::new();
    world.socket_dir = std::path::PathBuf::from("/Users/a b/.cache/agentctl/sockets");
    let repo = world.repo("repo");
    let socket = nvim_socket(&world.socket_dir, &repo.path).unwrap();
    world.write(&socket, "");
    let listening = world.zellij.session("a").nvim(0, &repo.path, &socket);

    let run = open(&world, &format!("{}/README.md", repo.path.display()), &world.root);

    assert_eq!(run.json()["focused"], true);
    assert_eq!(world.zellij.focused(), Some(("a".to_string(), listening)));
}

#[test]
fn it_still_opens_the_file_when_no_pane_listens_on_the_socket() {
    let world = World::new();
    let repo = world.repo("repo");
    let socket = nvim_socket(&world.socket_dir, &repo.path).unwrap();
    world.write(&socket, "");
    let a = world.zellij.session("a");
    a.nvim(0, &repo.path, &world.root.join("other.sock"));
    a.running(0, &repo.path, &format!("vim --listen {}", socket.display()));

    let run = open(&world, &format!("{}/README.md", repo.path.display()), &world.root);

    assert_eq!(run.json()["focused"], false);
    assert_eq!(world.zellij.focused(), None);
    assert_eq!(world.editor.opened().len(), 1);
}

#[test]
fn it_still_opens_the_file_when_zellij_cannot_focus_the_pane() {
    let world = World::new();
    let repo = world.repo("repo");
    let socket = nvim_socket(&world.socket_dir, &repo.path).unwrap();
    world.write(&socket, "");
    world.zellij.session("a").nvim(0, &repo.path, &socket);
    world.zellij.focus_fails();

    let run = open(&world, &format!("{}/README.md", repo.path.display()), &world.root);

    assert_eq!(run.json()["focused"], false);
    assert_eq!(world.editor.opened().len(), 1);
}

#[test]
fn it_does_not_focus_a_finished_pane_or_a_plugin_pane_that_mentions_the_socket() {
    let world = World::new();
    let repo = world.repo("repo");
    let socket = nvim_socket(&world.socket_dir, &repo.path).unwrap();
    world.write(&socket, "");
    let command = format!("nvim --listen {} .", socket.display());
    let a = world.zellij.session("a");
    a.finished(0, &repo.path, &command);
    a.plugin_running(0, &command);

    let run = open(&world, &format!("{}/README.md", repo.path.display()), &world.root);

    assert_eq!(run.json()["focused"], false);
    assert_eq!(world.zellij.focused(), None);
}
