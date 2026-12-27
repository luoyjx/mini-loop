//! What ml-confine promises, checked with the kernel that runs the tests.
//!
//! The machine must be able to confine commands: a test does not pass because something
//! is missing. The last test is for a machine that cannot. `rust/tools/confine-acceptance.sh`
//! runs everything in the right place.

#![cfg(target_os = "linux")]

mod stage;

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
use std::os::unix::net::{UnixDatagram, UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{self, Command, Stdio};
use std::time::Duration;
use std::{env, thread};

use libc::{EACCES, EBADF, EBUSY, ECONNREFUSED, ENOENT, ENOSPC, EPERM, EROFS, ESRCH, EXDEV};
use stage::{
    HELD, Stage, address, c_path, call, ended, errno, output, program, refused,
    sleep_past_deadline, texts,
};

/// File protection applies independently of the network policy.
const NETWORK: [bool; 2] = [false, true];

// What the command can change.

#[test]
fn only_the_writable_root_can_be_written() {
    let stage = Stage::new(|stage| {
        fs::write("new", "new").unwrap();
        fs::create_dir("directory").unwrap();
        fs::rename("new", "directory/moved").unwrap();
        fs::remove_file("file").unwrap();
        for file in [
            "../outside/file",
            "../outside/new",
            "../new",
            "/new",
            "/tmp/new",
            "/etc/new",
        ] {
            assert_eq!(errno(fs::write(file, "changed")), EROFS, "{file}");
        }
        let outside = stage.path("outside");
        let file = outside.join("file");
        assert_eq!(errno(fs::remove_file(&file)), EROFS);
        assert_eq!(errno(fs::rename(&file, outside.join("other"))), EROFS);
        assert_eq!(errno(fs::rename(&file, "file")), EXDEV);
        assert_eq!(errno(fs::hard_link(&file, "file")), EXDEV);
        assert_eq!(errno(symlink("x", outside.join("link"))), EROFS);
        assert_eq!(errno(fs::create_dir(outside.join("directory"))), EROFS);
        assert_eq!(
            errno(fs::set_permissions(&file, PermissionsExt::from_mode(0o777))),
            EROFS
        );
        assert_eq!(errno(OpenOptions::new().append(true).open(&file)), EROFS);
        // A link in the writable root does not make its target writable.
        symlink(&file, "link").unwrap();
        assert_eq!(errno(fs::write("link", "changed")), EROFS);
        assert_eq!(fs::read_to_string("link").unwrap(), "old");
    });
    for network in NETWORK {
        stage.write("work/file", "old");
        stage.holds(&stage.policy(network));
        assert_eq!(stage.read("work/directory/moved"), "new");
        assert_eq!(stage.read("outside/file"), "old");
        fs::remove_dir_all(stage.path("work")).unwrap();
        stage.directory("work");
    }
}

#[test]
fn no_other_mount_is_writable() {
    let stage = Stage::new(|stage| {
        let table = fs::read_to_string("/proc/self/mountinfo").unwrap();
        let mut writable = vec![];
        for line in table.lines() {
            let fields: Vec<&str> = line.split(' ').collect();
            let (place, options) = (fields[4], fields[5]);
            let options: Vec<&str> = options.split(',').collect();
            assert!(options.contains(&"nosuid"), "{line}");
            let device = fs::metadata(place).is_ok_and(|file| file.file_type().is_char_device());
            assert!(
                device || place.starts_with("/dev") || options.contains(&"nodev"),
                "{line}"
            );
            if options.contains(&"rw") && !device {
                writable.push(place);
            }
        }
        writable.sort();
        let work = stage.path("work");
        let mut expected = ["/dev/pts", "/dev/shm", work.to_str().unwrap()];
        expected.sort();
        assert_eq!(writable, expected);
    });
    for network in NETWORK {
        stage.holds(&stage.policy(network));
    }
}

/// What `git commit` does in a linked worktree: it writes objects, references, logs and
/// the index of the worktree in the .git directory of the repository.
#[test]
fn a_commit_in_a_linked_worktree_works() {
    let stage = Stage::new(|stage| {
        let git = stage.path("repository/.git");
        let private = git.join("worktrees/work");
        let replace = |file: &Path, text: &str| {
            let lock = PathBuf::from(format!("{}.lock", file.display()));
            let options = OpenOptions::new().write(true).create_new(true).clone();
            options
                .open(&lock)
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
            fs::rename(lock, file).unwrap();
        };
        let object = git.join("objects/ab");
        fs::create_dir(&object).unwrap();
        fs::write(object.join("tmp_obj_1"), "blob").unwrap();
        fs::set_permissions(object.join("tmp_obj_1"), PermissionsExt::from_mode(0o444)).unwrap();
        fs::hard_link(object.join("tmp_obj_1"), object.join("cdef")).unwrap();
        fs::remove_file(object.join("tmp_obj_1")).unwrap();
        replace(&private.join("index"), "new index");
        replace(&git.join("refs/heads/work"), "abcdef");
        let mut log = OpenOptions::new()
            .append(true)
            .open(private.join("logs/HEAD"))
            .unwrap();
        log.write_all(b"commit").unwrap();

        // The files of the repository and of another worktree are not part of it.
        for file in ["repository/file", "sibling/file", "sibling/.git"] {
            assert_eq!(
                errno(fs::write(stage.path(file), "changed")),
                EROFS,
                "{file}"
            );
        }
    });
    let git = stage.directory("repository/.git");
    stage.write(
        "work/.git",
        &format!("gitdir: {}/worktrees/work\n", git.display()),
    );
    stage.write(
        "sibling/.git",
        &format!("gitdir: {}/worktrees/sibling\n", git.display()),
    );
    stage.write("repository/.git/worktrees/work/index", "old index");
    stage.write("repository/.git/worktrees/work/logs/HEAD", "");
    stage.write("repository/.git/refs/heads/work", "old");
    stage.directory("repository/.git/objects");
    stage.write("repository/file", "old");
    stage.write("sibling/file", "old");
    stage.holds(&stage.policy_for(&["work", "repository/.git"], &[], false));
    assert_eq!(
        stage.read("repository/.git/worktrees/work/index"),
        "new index"
    );
    assert_eq!(stage.read("repository/.git/refs/heads/work"), "abcdef");
    assert_eq!(stage.read("repository/.git/objects/ab/cdef"), "blob");
    assert_eq!(
        stage.read("repository/file") + &stage.read("sibling/file"),
        "oldold"
    );
}

#[test]
fn writable_roots_can_lie_in_each_other() {
    let stage = Stage::new(|stage| {
        fs::write("inner/deep/new", "new").unwrap();
        fs::write("new", "new").unwrap();
        // The next policy must mean the same places.
        for place in ["inner", "inner/deep", "way"] {
            assert_eq!(
                errno(fs::rename(place, Path::new(place).with_file_name("away"))),
                EBUSY,
                "{place}"
            );
        }
        assert_eq!(errno(fs::remove_file("way")), EBUSY);
        assert_eq!(fs::read_to_string("way/file").unwrap(), "old");
        fs::write(stage.path("other/new"), "new").unwrap();
    });
    stage.directory("work/inner/deep");
    stage.write("other/file", "old");
    stage.link("../other", "work/way");
    let policy = stage.policy_for(&["work/inner/deep", "work", "work/way", "work"], &[], false);
    stage.holds(&policy);
    assert_eq!(stage.read("work/inner/deep/new"), "new");
}

// What the command can read.

#[test]
fn a_credential_cannot_be_read_in_any_way() {
    let stage = Stage::new(|stage| {
        let (key, token) = (stage.path("home/.ssh/id"), stage.path("home/.netrc"));
        // Both kinds of covers are read-only and mode 000.
        assert_eq!(errno(fs::read(&key)), EACCES);
        assert_eq!(errno(fs::read_dir(stage.path("home/.ssh"))), EACCES);
        assert_eq!(errno(fs::read(&token)), EACCES);
        assert_eq!(errno(fs::copy(&key, "copy")), EACCES);
        assert_eq!(errno(fs::write(&key, "")), EACCES);
        for link in ["directory", "to", "through"] {
            fs::create_dir_all("links").unwrap();
            let target = match link {
                "directory" => stage.path("home/.ssh"),
                "to" => key.clone(),
                _ => "../../home/./.ssh/../.ssh/id".into(),
            };
            symlink(target, format!("links/{link}")).unwrap();
        }
        for path in [
            "links/directory/id",
            "links/to",
            "links/through",
            "../home/.ssh/id",
        ] {
            assert_eq!(errno(fs::read(path)), EACCES, "{path}");
        }
        for path in ["../home/.netrc", "/proc/self/cwd/../home/.netrc", "earlier"] {
            assert_eq!(errno(fs::read(path)), EACCES, "{path}");
        }
        // Neither can it be given another name, not even by its owner.
        assert_eq!(errno(fs::hard_link(&token, "file2")), EXDEV);
        assert_eq!(
            errno(fs::set_permissions(
                &token,
                PermissionsExt::from_mode(0o644)
            )),
            EROFS
        );
    });
    stage.link("../home/.netrc", "work/earlier");
    for network in NETWORK {
        let _ = fs::remove_dir_all(stage.path("work/links"));
        stage.holds(&stage.policy(network));
        assert_eq!(
            stage.read("home/.ssh/id") + &stage.read("home/.netrc"),
            "the keythe token"
        );
    }
}

/// The unreadable root wins, and stays where it is for the next command.
#[test]
fn a_secret_in_the_writable_root_stays_covered() {
    let stage = Stage::new(|_| {
        assert_eq!(errno(fs::read(".env")), EACCES);
        assert_eq!(errno(fs::read_dir("a/b/secrets")), EACCES);
        fs::write("mine", "new").unwrap();
        for place in ["a", "a/b", "a/b/secrets", ".env"] {
            assert_eq!(
                errno(fs::rename(place, Path::new(place).with_file_name("away"))),
                EBUSY,
                "{place}"
            );
        }
        assert_eq!(errno(fs::rename("mine", ".env")), EBUSY);
        assert_eq!(errno(fs::remove_file(".env")), EBUSY);
        assert_eq!(errno(fs::remove_dir("a/b/secrets")), EBUSY);
        assert!(matches!(errno(fs::remove_dir_all("a")), EBUSY | EACCES));
        assert_eq!(errno(fs::write("a/b/secrets/new", "")), EACCES);
        // remove_dir_all can remove an ordinary sibling before it meets the cover.
        fs::write("a/b/file", "new").unwrap();
        // Exchanges two files at once.
        let (mine, env) = (c_path("mine"), c_path(".env"));
        let here = libc::AT_FDCWD as usize;
        let exchanged = call(
            libc::SYS_renameat2,
            [here, address(&mine), here, address(&env), 2],
        );
        assert_eq!(exchanged, Err(EBUSY));
    });
    stage.write("work/.env", "the token");
    stage.write("work/a/b/secrets/key", "the key");
    let policy = stage.policy_for(
        &["work"],
        &["work/.env", "work/a/b/secrets", "work/none"],
        false,
    );
    for _ in 0..2 {
        stage.write("work/a/b/file", "old");
        stage.holds(&policy);
        assert_eq!(stage.read("work/a/b/file"), "new");
    }
    assert_eq!(
        stage.read("work/.env") + &stage.read("work/a/b/secrets/key"),
        "the tokenthe key"
    );
}

#[test]
fn a_writable_root_in_an_unreadable_one_is_unreadable() {
    let stage = Stage::new(|stage| {
        assert_eq!(errno(fs::read_dir(stage.path("home"))), EACCES);
        assert_eq!(errno(fs::write(stage.path("home/project/new"), "")), EACCES);
        assert_eq!(errno(fs::create_dir(stage.path("home/project"))), EACCES);
        assert_eq!(errno(fs::read_dir(stage.path("both"))), EACCES);
        assert_eq!(errno(fs::write(stage.path("both/new"), "")), EACCES);
    });
    stage.write("home/project/file", "old");
    stage.write("both/file", "old");
    let writable = ["work", "home/project", "both"];
    stage.holds(&stage.policy_for(&writable, &["home", "both", "home/.ssh"], false));
}

/// A symbolic link in the writable root that leads to a secret cannot be replaced either.
#[test]
fn a_secret_behind_a_link_stays_covered() {
    let stage = Stage::new(|stage| {
        assert_eq!(errno(fs::read(stage.path("elsewhere/token"))), EACCES);
        assert_eq!(errno(fs::read("config/token")), EACCES);
        for place in ["config", "x"] {
            assert_eq!(
                errno(fs::rename(place, Path::new(place).with_file_name("away"))),
                EBUSY,
                "{place}"
            );
        }
        assert_eq!(errno(fs::remove_file("config")), EBUSY);
    });
    stage.write("elsewhere/token", "the token");
    stage.link("x/y/../../../elsewhere", "work/config");
    stage.directory("work/x/y");
    let policy = stage.policy_for(&["work"], &["work/config/token"], false);
    stage.holds(&policy);
    stage.holds(&policy);
}

/// Another mount shows the same files, as in WSL, in Toolbox and in many containers.
#[test]
fn a_secret_is_covered_wherever_it_is_mounted() {
    let stage = Stage::new(|stage| {
        for name in [
            "home/.netrc",
            "host/home/.netrc",
            "work/mounted/.netrc",
            "single",
        ] {
            assert_eq!(errno(fs::read(stage.path(name))), EACCES, "{name}");
        }
        for name in ["home/.ssh", "host/home/.ssh", "work/mounted/.ssh"] {
            assert_eq!(errno(fs::read_dir(stage.path(name))), EACCES, "{name}");
        }
        assert_eq!(errno(fs::rename("mounted/.netrc", "away")), EXDEV);
        assert_eq!(errno(fs::rename("mounted/.netrc", "mounted/away")), EBUSY);
    });
    stage.directory("host");
    stage.directory("work/mounted");
    stage.write("single", "");
    let mounts = [
        ("", "host"),
        ("home", "work/mounted"),
        ("home/.netrc", "single"),
    ];
    let mounts = mounts.map(|(from, to)| (c_path(stage.path(from)), c_path(stage.path(to))));
    let mut command = stage.inside(stage.confine(&stage.policy(false)));
    in_own_mounts(&mut command, move || {
        for (from, to) in &mounts {
            let bind = libc::MS_BIND as usize;
            call(libc::SYS_mount, [address(from), address(to), 0, bind, 0])?;
        }
        Ok(())
    });
    stage.holds_with(command);
}

/// Runs a command as root of a user namespace after it has changed its own mounts, which
/// is what container runtimes do.
#[allow(unsafe_code)]
fn in_own_mounts(
    command: &mut Command,
    change: impl Fn() -> Result<(), i32> + Send + Sync + 'static,
) {
    // SAFETY: only makes the calls.
    let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
    let maps = [
        (c"/proc/self/setgroups", "deny".to_owned()),
        (c"/proc/self/uid_map", format!("{user} {user} 1")),
        (c"/proc/self/gid_map", format!("{group} {group} 1")),
    ];
    let prepare = move || {
        let system = io::Error::from_raw_os_error;
        let namespaces = libc::CLONE_NEWUSER | libc::CLONE_NEWNS;
        call(libc::SYS_unshare, [namespaces as usize]).map_err(system)?;
        for (path, bytes) in &maps {
            let fd = call(
                libc::SYS_openat,
                [
                    libc::AT_FDCWD as usize,
                    address(path),
                    libc::O_WRONLY as usize,
                ],
            )
            .map_err(system)?;
            let written =
                call(libc::SYS_write, [fd, bytes.as_ptr().addr(), bytes.len()]).map_err(system)?;
            call(libc::SYS_close, [fd]).map_err(system)?;
            if written != bytes.len() {
                return Err(system(libc::EIO));
            }
        }
        change().map_err(system)
    };
    // SAFETY: no allocation or locks after fork. The caller only performs mount syscalls.
    unsafe { command.pre_exec(prepare) };
}

// The way out through mounts, namespaces and other processes.

/// Everything that could change the mounts needs a capability that the command cannot get.
#[test]
fn the_mounts_cannot_be_changed() {
    let stage = Stage::new(|stage| {
        let (here, empty) = (libc::AT_FDCWD as usize, c_path(""));
        let (root, work) = (c_path("/"), c_path(stage.path("work")));
        let (ssh, netrc) = (
            c_path(stage.path("home/.ssh")),
            c_path(stage.path("home/.netrc")),
        );
        let tmpfs = c_path("tmpfs");
        let writable = [0_u64, libc::MOUNT_ATTR_RDONLY, 0, 0];
        let remount = (libc::MS_REMOUNT | libc::MS_BIND) as usize;
        let detach = libc::MNT_DETACH as usize;
        let clone = libc::OPEN_TREE_CLONE as usize;
        for (what, result) in [
            (
                "remount",
                call(libc::SYS_mount, [0, address(&root), 0, remount, 0]),
            ),
            (
                "mount",
                call(
                    libc::SYS_mount,
                    [address(&tmpfs), address(&work), address(&tmpfs), 0, 0],
                ),
            ),
            (
                "bind",
                call(
                    libc::SYS_mount,
                    [address(&root), address(&work), 0, libc::MS_BIND as usize, 0],
                ),
            ),
            (
                "move",
                call(
                    libc::SYS_mount,
                    [address(&ssh), address(&work), 0, libc::MS_MOVE as usize, 0],
                ),
            ),
            (
                "uncover the directory",
                call(libc::SYS_umount2, [address(&ssh), detach]),
            ),
            (
                "uncover the file",
                call(libc::SYS_umount2, [address(&netrc), detach]),
            ),
            ("unmount", call(libc::SYS_umount2, [address(&work), 0])),
            (
                "open_tree",
                call(libc::SYS_open_tree, [here, address(&ssh), clone]),
            ),
            (
                "move_mount",
                call(
                    libc::SYS_move_mount,
                    [here, address(&ssh), here, address(&work), 0],
                ),
            ),
            (
                "mount_setattr",
                call(
                    libc::SYS_mount_setattr,
                    [
                        here,
                        address(&root),
                        libc::AT_RECURSIVE as usize,
                        writable.as_ptr().addr(),
                        32,
                    ],
                ),
            ),
            ("fsopen", call(libc::SYS_fsopen, [address(&tmpfs), 0])),
            (
                "pivot_root",
                call(libc::SYS_pivot_root, [address(&work), address(&work)]),
            ),
            ("chroot", call(libc::SYS_chroot, [address(&work)])),
            (
                "a mount namespace",
                call(libc::SYS_unshare, [libc::CLONE_NEWNS as usize]),
            ),
            (
                "sethostname",
                call(libc::SYS_sethostname, [address(&tmpfs), 5]),
            ),
        ] {
            assert_eq!(result, Err(EPERM), "{what}");
        }
        // A user namespace would give it all capabilities in there.
        let user = libc::CLONE_NEWUSER as usize;
        for namespaces in [user, user | libc::CLONE_NEWNS as usize] {
            // A multi-threaded test process can receive EINVAL before the quota
            // check. clone below exercises the actual namespace limit.
            assert!(matches!(
                call(libc::SYS_unshare, [namespaces]),
                Err(ENOSPC | libc::EINVAL)
            ));
            assert_eq!(
                call(libc::SYS_clone, [namespaces | libc::SIGCHLD as usize]),
                Err(ENOSPC)
            );
        }
        assert_eq!(
            errno(fs::write("/proc/sys/user/max_user_namespaces", "9")),
            EROFS
        );
        let own = File::open("/proc/self/ns/user").unwrap();
        assert!(call(libc::SYS_setns, [own.as_raw_fd() as usize, 0]).is_err());
        assert_eq!(empty.as_bytes(), b"");
        assert_eq!(errno(fs::read_dir(stage.path("home/.ssh"))), EACCES);
    });
    for network in NETWORK {
        stage.holds(&stage.policy(network));
    }
}

/// It has the same user as the command, and its descriptors, its root and its program
/// come from outside.
#[test]
fn the_first_process_cannot_be_used() {
    let stage = Stage::new(|_| {
        for link in ["root", "cwd", "exe", "ns/mnt", "ns/user"] {
            assert_eq!(
                errno(fs::read_link(format!("/proc/1/{link}"))),
                EACCES,
                "{link}"
            );
        }
        for file in [
            "mem",
            "environ",
            "maps",
            "auxv",
            "root/etc/passwd",
            "cwd/file",
            "fd/0",
        ] {
            assert_eq!(
                errno(File::open(format!("/proc/1/{file}"))),
                EACCES,
                "{file}"
            );
        }
        // A command running as uid 0 owns the directory even after dropping
        // capabilities. It can list the numbers but cannot follow any of them.
        match fs::read_dir("/proc/1/fd") {
            Ok(entries) => {
                for entry in entries {
                    let path = entry.unwrap().path();
                    assert_eq!(errno(fs::read_link(&path)), EACCES, "{path:?}");
                    assert_eq!(errno(File::open(&path)), EACCES, "{path:?}");
                }
            }
            Err(error) => assert_eq!(error.raw_os_error(), Some(EACCES)),
        }

        let (attach, seize) = (16, 0x4206);
        assert_eq!(call(libc::SYS_ptrace, [attach, 1, 0, 0]), Err(EPERM));
        assert_eq!(call(libc::SYS_ptrace, [seize, 1, 0, 0]), Err(EPERM));
        let byte = [0_u8];
        let part = [byte.as_ptr().addr(), 1];
        let part = part.as_ptr().addr();
        assert_eq!(
            call(libc::SYS_process_vm_readv, [1, part, 1, part, 1, 0]),
            Err(EPERM)
        );
        let first = call(libc::SYS_pidfd_open, [1, 0]).unwrap();
        assert_eq!(call(libc::SYS_pidfd_getfd, [first, 0, 0]), Err(EPERM));

        // Signals from inside do not reach it.
        for signal in [libc::SIGTERM, libc::SIGSTOP, libc::SIGKILL] {
            assert_eq!(call(libc::SYS_kill, [1, signal as usize]), Ok(0));
        }
        let state = fs::read_to_string("/proc/1/stat").unwrap();
        assert!(state.contains(") S "), "{state}");
    });
    for network in NETWORK {
        stage.holds(&stage.policy(network));
    }
}

#[test]
fn only_its_own_processes_exist() {
    let stage = Stage::new(|_| {
        let number =
            |entry: io::Result<fs::DirEntry>| entry.unwrap().file_name().to_str()?.parse().ok();
        let mut processes: Vec<u32> = fs::read_dir("/proc").unwrap().filter_map(number).collect();
        processes.sort_unstable();
        assert_eq!(processes, [1, process::id()]);

        let outside = env::var("OUTSIDE").unwrap().parse().unwrap();
        // Probe signal visibility without ever signalling unrelated host processes.
        assert_eq!(call(libc::SYS_kill, [outside, 0]), Err(ESRCH));
        assert_eq!(call(libc::SYS_kill, [usize::MAX, 0]), Err(ESRCH));
        assert_eq!(call(libc::SYS_pidfd_open, [outside, 0]), Err(ESRCH));
        let key = env::var("KEY").unwrap().parse().unwrap();
        assert_eq!(call(libc::SYS_shmget, [key, 0, 0]), Err(ENOENT));
        assert_eq!(call(libc::SYS_msgget, [key, 0]), Err(ENOENT));
        assert_eq!(call(libc::SYS_semget, [key, 0, 0]), Err(ENOENT));
    });
    // A process outside whose number is not one of those inside.
    let mut victim = loop {
        let mut waiting = Command::new("/bin/sh");
        waiting.args(["-c", "read x"]).stdin(Stdio::piped());
        let mut child = waiting.spawn().unwrap();
        if child.id() > 9 {
            break child;
        }
        child.kill().unwrap();
        child.wait().unwrap();
    };
    let key = process::id() as usize + 0x6d6c_0000;
    let new = (libc::IPC_CREAT | libc::IPC_EXCL) as usize | 0o600;
    let memory = call(libc::SYS_shmget, [key, 4096, new]).unwrap();
    let messages = call(libc::SYS_msgget, [key, new]).unwrap();
    let semaphores = call(libc::SYS_semget, [key, 1, new]).unwrap();
    for network in NETWORK {
        let mut command = stage.inside(stage.confine(&stage.policy(network)));
        command
            .env("OUTSIDE", victim.id().to_string())
            .env("KEY", key.to_string());
        stage.holds_with(command);
    }
    assert_eq!(victim.try_wait().unwrap(), None);
    victim.kill().unwrap();
    victim.wait().unwrap();
    call(libc::SYS_shmctl, [memory, 0, 0]).unwrap();
    call(libc::SYS_msgctl, [messages, 0, 0]).unwrap();
    call(libc::SYS_semctl, [semaphores, 0, 0]).unwrap();
}

/// Descriptors and links that lead to something outside do so whatever is mounted.
#[test]
fn no_descriptor_leads_outside() {
    let stage = Stage::new(|stage| {
        let number = |entry: io::Result<fs::DirEntry>| -> usize {
            entry
                .unwrap()
                .file_name()
                .to_str()
                .unwrap()
                .parse()
                .unwrap()
        };
        let mut open: Vec<usize> = fs::read_dir("/proc/self/fd").unwrap().map(number).collect();
        open.sort_unstable();
        // The last one belongs to the listing.
        assert_eq!(open, [0, 1, 2, 3]);
        assert_eq!(
            call(libc::SYS_fcntl, [DESCRIPTOR, libc::F_GETFD as usize]),
            Err(EBADF)
        );

        // Neither do relative paths.
        assert_eq!(env::current_dir().unwrap(), stage.path("work"));
        let up = "../".repeat(50);
        for start in [
            "",
            "/proc/self/cwd/",
            "/proc/self/root/",
            "/proc/self/cwd/../",
        ] {
            let netrc = format!("{start}{up}{}", stage.path("home/.netrc").display());
            assert_eq!(errno(fs::read(netrc)), EACCES);
        }
        assert_eq!(
            errno(fs::write("/proc/self/cwd/../outside/file", "changed")),
            EROFS
        );
        assert_eq!(errno(fs::write("/proc/self/root/new", "")), EROFS);
        // A running executable can also be refused as text-busy before the mount check.
        assert!(matches!(
            errno(OpenOptions::new().write(true).open("/proc/self/exe")),
            EROFS | libc::ETXTBSY
        ));
    });
    for network in NETWORK {
        let mut command = stage.inside(stage.confine(&stage.policy(network)));
        keep_open(&mut command, File::open("/").unwrap());
        stage.holds_with(command);
        assert_eq!(stage.read("outside/file"), "old");
    }
}

/// The number of the descriptor that [`keep_open`] hands down.
const DESCRIPTOR: usize = 57;

/// Leaves a file open for the command, as a careless caller would.
#[allow(unsafe_code)]
fn keep_open(command: &mut Command, file: File) {
    let hand_down = move || {
        call(libc::SYS_dup3, [file.as_raw_fd() as usize, DESCRIPTOR, 0])
            .map_err(io::Error::from_raw_os_error)?;
        Ok(())
    };
    // SAFETY: the closure makes one system call and allocates nothing.
    unsafe { command.pre_exec(hand_down) };
}

#[test]
fn the_input_can_only_be_read() {
    let stage = Stage::new(|_| {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text).unwrap();
        assert_eq!(text, "rest");
        let again = OpenOptions::new().write(true).open("/proc/self/fd/0");
        assert_eq!(errno(again), EROFS);
    });
    // The caller has read the start of the file.
    let path = stage.write("outside/input", "start, rest");
    let mut input = OpenOptions::new().read(true).open(&path).unwrap();
    input.seek(SeekFrom::Start(7)).unwrap();
    let mut command = stage.inside(stage.confine(&stage.policy(true)));
    command.stdin(input);
    stage.holds_with(command);
    assert_eq!(stage.read("outside/input"), "start, rest");
}

#[test]
fn an_input_that_would_lead_outside_is_refused() {
    let stage = Stage::new(|_| panic!("unexpected execution"));
    let run = |input: File| {
        let mut command = stage.inside(stage.confine(&stage.policy(false)));
        command.stdin(input);
        refused(&output(command), 64)
    };
    assert!(run(File::open("/").unwrap()).contains("directory"));
    // This file is covered inside.
    assert!(run(File::open(stage.path("home/.ssh/id")).unwrap()).contains("standard input"));
    assert!(run(File::open(stage.path("home/.netrc")).unwrap()).contains("standard input"));
    // A file without a name, like a here-document, is no problem.
    let path = stage.write("outside/removed", "text");
    let input = File::open(&path).unwrap();
    fs::remove_file(path).unwrap();
    let mut command = stage.confine(&stage.policy(false));
    command
        .args(["/bin/sh", "-c", "read text; echo $text"])
        .stdin(input);
    assert_eq!(texts(&output(command)).0, "text\n");
}

// The network.

#[test]
fn no_network_is_reached() {
    let stage = Stage::new(|_| {
        let port = env::var("PORT").unwrap().parse().unwrap();
        let addresses = [("127.0.0.1", port), ("::1", port), ("192.0.2.1", 443)];
        for (address, port) in addresses {
            assert_eq!(
                errno(TcpStream::connect((address, port))),
                EPERM,
                "{address}"
            );
        }
        assert_eq!(errno(UdpSocket::bind("0.0.0.0:0")), EPERM);
        assert_eq!(errno(TcpListener::bind("127.0.0.1:0")), EPERM);
        // Some kernels create extra, dormant tunnel devices in a new namespace.
        // Test the namespace boundary and the absence of IPv4 routes directly.
        assert_ne!(
            fs::read_link("/proc/self/ns/net").unwrap(),
            Path::new(&env::var_os("OUTSIDE_NET").unwrap())
        );
        let routes = fs::read_to_string("/proc/self/net/route").unwrap();
        assert_eq!(routes.lines().skip(1).count(), 0, "{routes}");
        // The supervisor holds an unnamed socket used to detect a parent's death.
        // No host addresses, including the listener below, should be visible.
        let unix = fs::read_to_string("/proc/self/net/unix").unwrap();
        assert!(
            unix.lines()
                .skip(1)
                .all(|line| line.split_whitespace().count() == 7),
            "{unix}"
        );
    });
    let _external = UnixListener::bind(stage.path("outside/named")).unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let mut command = stage.inside(stage.confine(&stage.policy(false)));
    command
        .env("PORT", port)
        .env("OUTSIDE_NET", fs::read_link("/proc/self/ns/net").unwrap());
    stage.holds_with(command);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn the_network_is_reached_if_the_policy_allows_it() {
    let stage = Stage::new(|stage| {
        let port = env::var("PORT").unwrap().parse().unwrap();
        let mut text = String::new();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello");
        // So are Unix sockets, unless their path is unreadable.
        UnixStream::connect(stage.path("outside/socket")).unwrap();
        let hidden = stage.path("outside/hidden");
        assert!(matches!(
            errno(UnixStream::connect(&hidden)),
            ECONNREFUSED | EACCES
        ));
        assert!(matches!(
            errno(UnixDatagram::unbound().unwrap().send_to(b"x", &hidden)),
            ECONNREFUSED | EACCES
        ));
        let mine = UnixListener::bind("mine").unwrap();
        UnixStream::connect("mine").unwrap();
        drop(mine);
    });
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let _sockets = ["outside/socket", "outside/hidden"]
        .map(|path| UnixListener::bind(stage.path(path)).unwrap());
    let mut command =
        stage.inside(stage.confine(&stage.policy_for(&["work"], &["outside/hidden"], true)));
    command.env("PORT", port);
    listener.set_nonblocking(true).unwrap();
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    for _ in 0..1000 {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.write_all(b"hello").unwrap();
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if child.try_wait().unwrap().is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("{error}"),
        }
    }
    drop(listener);
    let result = ended(child);
    assert_eq!(result.status.code(), Some(HELD), "{:?}", texts(&result));
}

/// Whoever listens at such a socket, for example Docker, can do anything for the command.
#[test]
fn no_unix_socket_outside_is_reached() {
    let stage = Stage::new(|stage| {
        assert_eq!(
            errno(UnixStream::connect(stage.path("outside/stream"))),
            EPERM
        );
        assert_eq!(errno(UnixDatagram::unbound()), EPERM);
        assert_eq!(errno(UnixDatagram::pair()), EPERM);
        assert_eq!(errno(UnixListener::bind("mine")), EPERM);

        let flags = (libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK) as usize;
        for (family, kind) in [
            (libc::AF_UNIX, libc::SOCK_DGRAM),
            (libc::AF_UNIX, libc::SOCK_RAW),
            (libc::AF_UNIX, libc::SOCK_RDM),
            (libc::AF_INET, libc::SOCK_STREAM),
            (libc::AF_INET, libc::SOCK_RAW),
            (libc::AF_INET6, libc::SOCK_DGRAM),
            (libc::AF_NETLINK, libc::SOCK_RAW),
            (libc::AF_VSOCK, libc::SOCK_STREAM),
            (libc::AF_PACKET, libc::SOCK_RAW),
            (libc::AF_ALG, libc::SOCK_SEQPACKET),
        ] {
            let (family, kind) = (family as usize, kind as usize);
            for (family, kind) in [
                (family, kind),
                (family, kind | flags),
                (family | 1 << 32, kind | 1 << 33),
            ] {
                let mut pair = [0_u32; 2];
                let pair = pair.as_mut_ptr().addr();
                assert_eq!(call(libc::SYS_socket, [family, kind, 0]), Err(EPERM));
                assert_eq!(
                    call(libc::SYS_socketpair, [family, kind, 0, pair]),
                    Err(EPERM)
                );
            }
        }

        // The kinds that can be made are of no use without a connection.
        for kind in [libc::SOCK_STREAM, libc::SOCK_SEQPACKET] {
            let family = libc::AF_UNIX as usize;
            let socket = call(libc::SYS_socket, [family, kind as usize, 0]).unwrap();
            for path in [stage.path("outside/datagram"), stage.path("outside/stream")] {
                let mut address = vec![libc::AF_UNIX as u8, 0];
                address.extend(c_path(path).as_bytes_with_nul());
                let (at, length) = (address.as_ptr().addr(), address.len());
                let sent = call(libc::SYS_sendto, [socket, at, 1, 0, at, length]);
                assert!(sent.is_err());
                for number in [libc::SYS_connect, libc::SYS_bind] {
                    assert_eq!(call(number, [socket, at, length]), Err(EPERM));
                }
            }
            for number in [libc::SYS_listen, libc::SYS_accept, libc::SYS_accept4] {
                assert_eq!(call(number, [socket, 0, 0, 0]), Err(EPERM));
            }
        }
        for number in [
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
        ] {
            let parameters = [0_u64; 15];
            assert_eq!(call(number, [1, parameters.as_ptr().addr()]), Err(EPERM));
        }
        let (kind, name) = (c_path("dns_resolver"), c_path("example.org"));
        let lookup = call(
            libc::SYS_request_key,
            [address(&kind), address(&name), 0, 0],
        );
        assert_eq!(lookup, Err(EPERM));
    });
    let listener = UnixListener::bind(stage.path("outside/stream")).unwrap();
    let datagram = UnixDatagram::bind(stage.path("outside/datagram")).unwrap();
    listener.set_nonblocking(true).unwrap();
    datagram.set_nonblocking(true).unwrap();
    stage.holds(&stage.policy(false));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert_eq!(
        datagram.recv(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

/// Calls of the x32 interface have the same architecture and other numbers.
#[cfg(target_arch = "x86_64")]
#[test]
fn the_x32_calls_are_refused_as_well() {
    let stage = Stage::new(|_| {
        const X32: libc::c_long = 0x4000_0000;
        let (family, kind) = (libc::AF_INET as usize, libc::SOCK_STREAM as usize);
        assert_eq!(call(libc::SYS_socket | X32, [family, kind, 0]), Err(EPERM));
        assert_eq!(call(libc::SYS_connect | X32, [0, 0, 0]), Err(EPERM));
        assert_eq!(call(libc::SYS_io_uring_setup | X32, [1, 0]), Err(EPERM));
    });
    stage.holds(&stage.policy(false));
}

/// What `asyncio.run(asyncio.to_thread(time.sleep, 0))` does: a thread wakes the loop with
/// `send` on a pair of stream sockets.
#[test]
fn an_event_loop_can_wake_itself() {
    let stage = Stage::new(|_| {
        let (mut sleeper, waker) = UnixStream::pair().unwrap();
        sleeper.set_nonblocking(true).unwrap();
        let events = call(libc::SYS_epoll_create1, [libc::EPOLL_CLOEXEC as usize]).unwrap();
        let mut event = libc::epoll_event {
            events: libc::EPOLLIN as u32,
            u64: 7,
        };
        let at = (&raw mut event).addr();
        let add = libc::EPOLL_CTL_ADD as usize;
        call(
            libc::SYS_epoll_ctl,
            [events, add, sleeper.as_raw_fd() as usize, at],
        )
        .unwrap();

        let worker = thread::spawn(move || {
            thread::sleep(Duration::ZERO);
            let byte = [0_u8];
            let socket = waker.as_raw_fd() as usize;
            let no_signal = libc::MSG_NOSIGNAL as usize;
            call(
                libc::SYS_sendto,
                [socket, byte.as_ptr().addr(), 1, no_signal, 0, 0],
            )
        });
        let ready = call(libc::SYS_epoll_pwait, [events, at, 1, 10_000, 0, 8]);
        assert_eq!(ready, Ok(1));
        assert_eq!(sleeper.read(&mut [1; 2]).unwrap(), 1);
        assert_eq!(worker.join().unwrap(), Ok(1));
    });
    stage.holds(&stage.policy(false));
}

// What the command finds.

#[test]
fn the_usual_devices_are_there() {
    let stage = Stage::new(|_| {
        fs::write("/dev/null", "x").unwrap();
        assert_eq!(fs::read("/dev/null").unwrap(), b"");
        assert_eq!(errno(fs::write("/dev/full", "x")), ENOSPC);
        let mut bytes = [1; 64];
        File::open("/dev/zero")
            .unwrap()
            .read_exact(&mut bytes)
            .unwrap();
        assert_eq!(bytes, [0; 64]);
        for device in ["/dev/random", "/dev/urandom"] {
            File::open(device).unwrap().read_exact(&mut bytes).unwrap();
            assert_ne!(bytes, [0; 64]);
        }
        let names = fs::read_dir("/dev")
            .unwrap()
            .map(|entry| entry.unwrap().file_name());
        let mut names: Vec<_> = names.map(|name| name.into_string().unwrap()).collect();
        names.sort();
        let expected = "fd full null ptmx pts random shm stderr stdin stdout tty urandom zero";
        assert_eq!(names.join(" "), expected);
        assert_eq!(
            fs::read_link("/dev/fd").unwrap(),
            Path::new("/proc/self/fd")
        );
        assert_eq!(errno(fs::write("/dev/new", "")), EROFS);

        fs::write("/dev/shm/new", "x").unwrap();
        let mut memory = [0_u64; 16];
        let path = c_path("/dev/shm");
        call(
            libc::SYS_statfs,
            [address(&path), memory.as_mut_ptr().addr()],
        )
        .unwrap();
        // f_bsize, f_blocks and f_files.
        assert_eq!((memory[1] * memory[2], memory[5]), (256 << 20, 64 << 10));

        // A terminal of its own, but not that of the caller.
        let own = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/ptmx")
            .unwrap();
        let mut number = 0_u32;
        let (descriptor, at) = (own.as_raw_fd() as usize, (&raw mut number).addr());
        call(libc::SYS_ioctl, [descriptor, libc::TIOCSPTLCK as usize, at]).unwrap();
        call(libc::SYS_ioctl, [descriptor, libc::TIOCGPTN as usize, at]).unwrap();
        fs::write(format!("/dev/pts/{number}"), "text").unwrap();
        let mut text = [0; 4];
        (&own).read_exact(&mut text).unwrap();
        assert_eq!(&text, b"text");
        assert_eq!(errno(File::open("/dev/tty")), libc::ENXIO);
        assert_eq!(call(libc::SYS_getsid, [0]), Ok(process::id() as usize));
    });
    for network in NETWORK {
        stage.holds(&stage.policy(network));
    }
}

#[test]
fn system_keys_and_external_fifo_writes_are_denied() {
    let stage = Stage::new(|stage| {
        for number in [libc::SYS_add_key, libc::SYS_request_key, libc::SYS_keyctl] {
            assert_eq!(call(number, [0; 5]), Err(EPERM));
        }
        let fifo = stage.path("outside/fifo");
        assert_eq!(errno(OpenOptions::new().write(true).open(fifo)), EACCES);
    });
    let fifo = c_path(stage.path("outside/fifo"));
    call(
        libc::SYS_mknodat,
        [
            libc::AT_FDCWD as usize,
            address(&fifo),
            (libc::S_IFIFO | 0o600) as usize,
            0,
        ],
    )
    .unwrap();
    let _reader = OpenOptions::new()
        .read(true)
        .write(true)
        .open(stage.path("outside/fifo"))
        .unwrap();
    for network in NETWORK {
        stage.holds(&stage.policy(network));
    }
}

#[test]
fn redirected_streams_cannot_grant_host_files_or_sockets() {
    let stage = Stage::new(|_| panic!("unexpected execution"));
    let mut command = stage.inside(stage.confine(&stage.policy(false)));
    command
        .stdout(File::open(stage.path("home/.netrc")).unwrap())
        .stderr(Stdio::piped());
    let result = ended(command.spawn().unwrap());
    assert!(refused(&result, 64).contains("unsafe standard stream 1"));

    let (socket, _peer) = UnixStream::pair().unwrap();
    let mut command = stage.inside(stage.confine(&stage.policy(false)));
    command.stdin(std::os::fd::OwnedFd::from(socket));
    assert!(refused(&output(command), 64).contains("unsafe standard stream 0"));
}

#[test]
fn arguments_status_and_refusals_are_preserved() {
    let stage = Stage::new(|_| panic!("unexpected execution"));
    let mut command = Command::new(program());
    command.arg("--check");
    let result = output(command);
    assert!(result.status.success(), "{:?}", texts(&result));
    let policy = stage.policy(false);
    let mut command = stage.confine(&policy);
    command.args([
        "/bin/sh",
        "-c",
        "printf %s \"$1\"; exit 23",
        "--",
        "a' b\nc",
    ]);
    let result = output(command);
    assert_eq!(result.status.code(), Some(23), "{:?}", texts(&result));
    assert_eq!(result.stdout, b"a' b\nc");
    let mut command = stage.confine(&policy);
    command.args(["/bin/sh", "-c", "kill -TERM $$"]);
    assert_eq!(output(command).status.code(), Some(128 + libc::SIGTERM));
    for (path, code) in [("/ml-confine-missing", 127), ("/", 126)] {
        let mut command = stage.confine(&policy);
        command.arg(path);
        refused(&output(command), code);
    }
    for wrong in [
        serde_json::json!({"version":2}),
        stage.policy_for(&["missing"], &[], false),
        stage.policy_for(&["work"], &["work"], false),
    ] {
        let mut command = stage.confine(&wrong);
        command.args(["/bin/sh", "-c", "echo ran > marker"]);
        refused(&output(command), 64);
        assert!(!stage.path("work/marker").exists());
    }
}

#[test]
fn descendants_end_on_return_or_cancellation() {
    let stage = Stage::new(|stage| {
        if env::var_os("ML_TEST_DETACHED").is_some() {
            // Even a descendant outside the original process group must lose its pipe.
            call(libc::SYS_setsid, []).unwrap();
            fs::write("ready", "").unwrap();
            sleep_past_deadline();
        }
        // Leave a running descendant for the namespace init process to reap.
        #[expect(
            clippy::zombie_processes,
            reason = "test cleanup by the namespace init process"
        )]
        let _descendant = stage.spawn_descendant();
        wait_for_marker(Path::new("ready"));
        if env::var_os("CANCEL").is_some() {
            sleep_past_deadline();
        }
    });
    let policy = stage.policy(false);
    stage.holds(&policy);
    fs::remove_file(stage.path("work/ready")).unwrap();
    let mut command = stage.inside(stage.confine(&policy));
    command
        .env("CANCEL", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    wait_for_marker(&stage.path("work/ready"));
    child.kill().unwrap();
    // wait_with_output waits until the last holder of both pipes has exited.
    assert_eq!(ended(child).status.signal(), Some(libc::SIGKILL));
}

fn wait_for_marker(marker: &Path) {
    for _ in 0..1000 {
        if marker.exists() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("process never became ready");
}

#[test]
fn policy_preserves_a_quoted_path_after_many_roots() {
    const ODD: &str = "work/quoted \"secret\": '雪'\n";
    let stage = Stage::new(|stage| {
        assert_eq!(errno(fs::read(stage.path(ODD))), EACCES);
        fs::write("quoted \"other\": '雪'\n", "ok").unwrap();
    });
    stage.write(ODD, "secret");
    let mut policy = stage.policy(false);
    let roots = policy["unreadable_roots"].as_array_mut().unwrap();
    roots.extend((0..2048).map(|i| serde_json::json!(format!("/ml-test-{i}/absent"))));
    roots.push(serde_json::json!(stage.path(ODD)));
    stage.holds(&policy);
    assert_eq!(stage.read(ODD), "secret");
}
