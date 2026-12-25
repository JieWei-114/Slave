//! Ends a program with all it started. Its process group is not enough: Claude Code, as a shell
//! does, gives each command a group of its own, so a running command would go on without it.

use std::collections::HashSet;

/// How often it is looked again for what was started in the meantime.
const ROUNDS: usize = 5;

#[derive(Clone, Copy)]
struct Process {
    pid: i32,
    parent: i32,
    group: i32,
    /// Seconds and microseconds: with it, another process that got the same id is told apart.
    began: (u64, u64),
}

fn process(pid: i32) -> Option<Process> {
    // SAFETY: all of it is numbers, for which zero is a value
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(size_of_val(&info)).ok()?;
    let to = std::ptr::from_mut(&mut info).cast();
    // SAFETY: no more than `size` bytes are written, which is what it has
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, to, size) };
    (got == size).then_some(Process {
        pid,
        parent: i32::try_from(info.pbi_ppid).ok()?,
        group: i32::try_from(info.pbi_pgid).ok()?,
        began: (info.pbi_start_tvsec, info.pbi_start_tvusec),
    })
}

/// Every process of the user's.
fn all() -> Vec<Process> {
    // more than there can be at a time
    let mut pids = vec![0_i32; 100_000];
    let size = i32::try_from(size_of_val(pids.as_slice())).unwrap_or(0);
    // SAFETY: no more than `size` bytes are written, which is what it has
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids.into_iter().filter(|pid| *pid > 1).filter_map(process).collect()
}

/// The program, what descends from it, and whatever shares a group with one of them.
fn family(root: i32, all: &[Process], own_group: i32) -> Vec<Process> {
    let (mut pids, mut groups) = (HashSet::from([root]), HashSet::from([root]));
    loop {
        let before = pids.len();
        for p in all {
            if pids.contains(&p.pid) || pids.contains(&p.parent) || groups.contains(&p.group) {
                pids.insert(p.pid);
                if p.group != own_group {
                    groups.insert(p.group);
                }
            }
        }
        if pids.len() == before {
            return all.iter().filter(|p| pids.contains(&p.pid)).copied().collect();
        }
    }
}

fn signal(to: &Process, signal: i32) {
    // looked at again right before: the id may belong to another by now
    if process(to.pid).is_some_and(|p| p.began == to.began) {
        // SAFETY: takes no pointer
        unsafe { libc::kill(to.pid, signal) };
    }
}

/// `pid` was started by Slave itself, as the first of a group.
pub(super) fn end(pid: Option<i32>) {
    let Some(root) = pid else { return };
    // SAFETY: they take nothing
    let (own, own_group) = unsafe { (libc::getpid(), libc::getpgrp()) };
    // it is over, and its id is another's
    if process(root).is_some_and(|p| p.parent != own) {
        return;
    }
    // each is halted before any is ended: the children of one that ended cannot be told any more
    let mut found: Vec<Process> = vec![];
    for _ in 0..ROUNDS {
        let mut new = family(root, &all(), own_group);
        new.retain(|p| p.pid != own && found.iter().all(|f| (f.pid, f.began) != (p.pid, p.began)));
        if new.is_empty() {
            break;
        }
        new.iter().for_each(|p| signal(p, libc::SIGSTOP));
        found.extend(new);
    }
    found.iter().for_each(|p| signal(p, libc::SIGKILL));
    // SAFETY: takes no pointer; without anyone in this group it does nothing
    unsafe { libc::killpg(root, libc::SIGKILL) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_all_that_descends_or_shares_a_group_and_nobody_else() {
        let p = |pid, parent, group| Process { pid, parent, group, began: (0, 0) };
        // 10 is the agent, 20 its command in a group of its own, 21 what that left behind
        let all =
            [p(5, 1, 5), p(10, 5, 10), p(21, 1, 20), p(20, 10, 20), p(30, 20, 30), p(6, 5, 5)];

        let mut pids: Vec<i32> = family(10, &all, 5).iter().map(|p| p.pid).collect();
        pids.sort_unstable();

        assert_eq!(pids, [10, 20, 21, 30]);
    }
}
