const CAT: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/cat");
const ENVIRON_CMDLINE: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/environ_cmdline");
const EXEC: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/exec");
const FD: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/fd");
const FORK: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/fork");
const GETDENTS64: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/getdents64");
const HELLO_WORLD: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/hello_world");
const INIT_PROC: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/init_proc");
const LS: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/ls");
const NEWFSTATAT: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/newfstatat");
const PIPE: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/pipe");
const PROCFS: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/procfs");
const RAMFS: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/ramfs");
const READ_STDIN: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/read_stdin");
const REPARENT: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/reparent");
const RR_TEST: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/rr_test");
const SHELL: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/shell");
const STAT: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/stat");
const STATUS: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/status");
const WAIT: &[u8] =
    include_bytes_aligned::include_bytes_aligned!(32, "../../target/user_prog/wait");

pub fn init() {
    super::USER_PROGS.call_once(|| {
        let mut user_progs = alloc::collections::btree_map::BTreeMap::new();
        user_progs.insert("cat", CAT);
        user_progs.insert("environ_cmdline", ENVIRON_CMDLINE);
        user_progs.insert("exec", EXEC);
        user_progs.insert("fd", FD);
        user_progs.insert("fork", FORK);
        user_progs.insert("getdents64", GETDENTS64);
        user_progs.insert("hello_world", HELLO_WORLD);
        user_progs.insert("init_proc", INIT_PROC);
        user_progs.insert("ls", LS);
        user_progs.insert("newfstatat", NEWFSTATAT);
        user_progs.insert("pipe", PIPE);
        user_progs.insert("procfs", PROCFS);
        user_progs.insert("ramfs", RAMFS);
        user_progs.insert("read_stdin", READ_STDIN);
        user_progs.insert("reparent", REPARENT);
        user_progs.insert("rr_test", RR_TEST);
        user_progs.insert("shell", SHELL);
        user_progs.insert("stat", STAT);
        user_progs.insert("status", STATUS);
        user_progs.insert("wait", WAIT);
        user_progs
    });
}
