//! The system calls that a command cannot make, because neither a namespace nor a mount
//! limits what they reach.
//!
//! - The kernel keeps keys for each user: passwords, tickets, whatever programs entrust to
//!   it. In every namespace the user owns the same ones, and `request_key` even lets the
//!   kernel start a program outside the confinement.
//! - Without network: a network namespace keeps the command from other machines, but not
//!   from a Unix socket that has a path. A read-only mount does not prevent connecting to
//!   one, and whoever listens there, such as Docker, may do anything for the command.

use std::iter;

use seccompiler::{
    BackendError, BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition,
    SeccompFilter, SeccompRule, TargetArch,
};

/// Added to the numbers of the x32 interface. For the kernel its calls have the same
/// architecture as the other ones of x86-64.
const X32: i64 = 0x4000_0000;

/// The bits of a socket type that are not flags.
const TYPE: u64 = 0xf;

/// The numbers of the calls that the filter is about.
struct Calls {
    /// add_key, request_key and keyctl, which are never allowed.
    keys: [i64; 3],
    /// connect, bind, listen, accept, accept4, io_uring_setup, io_uring_enter and
    /// io_uring_register, which are not allowed without network.
    connections: [i64; 8],
    /// socket and socketpair, which are allowed for some kinds of sockets then.
    sockets: [i64; 2],
}

const X86_64: Calls = Calls {
    keys: [248, 249, 250],
    connections: [42, 49, 50, 43, 288, 425, 426, 427],
    sockets: [41, 53],
};

const AARCH64: Calls = Calls {
    keys: [217, 218, 219],
    connections: [203, 200, 201, 202, 242, 425, 426, 427],
    sockets: [198, 199],
};

/// The filter for a processor architecture. It kills a program that makes calls of another
/// one, because the same numbers mean other calls there.
///
/// Without network:
/// - Only Unix sockets that have to be connected can be made. A datagram can be sent to any
///   path without a connection, and a raw Unix socket is a datagram socket, too.
/// - No socket can be connected, bound or listened on. `sendto` is allowed, because `send`
///   is made of it, and it needs a connection as well.
/// - io_uring would make all these calls past the filter.
pub fn program(architecture: TargetArch, allow_network: bool) -> Result<BpfProgram, BackendError> {
    let calls = match architecture {
        TargetArch::x86_64 => X86_64,
        TargetArch::aarch64 => AARCH64,
        other => return Err(BackendError::InvalidTargetArch(format!("{other:?}"))),
    };
    // Without a rule about its arguments, every form of a call is refused.
    let mut rules: Vec<_> = calls.keys.map(|call| (call, vec![])).into();
    if !allow_network {
        let unwanted = unwanted_sockets()?;
        rules.extend(calls.connections.map(|call| (call, vec![])));
        rules.extend(calls.sockets.map(|call| (call, unwanted.clone())));
    }
    if architecture == TargetArch::x86_64 {
        rules.extend(
            rules
                .clone()
                .into_iter()
                .map(|(call, rule)| (call | X32, rule)),
        );
    }
    let refuse = SeccompAction::Errno(libc::EPERM as u32);
    let rules = rules.into_iter().collect();
    SeccompFilter::new(rules, SeccompAction::Allow, refuse, architecture)?.try_into()
}

/// One rule for each reason to refuse a socket. The kernel ignores the upper half of both
/// arguments, and so do the rules.
fn unwanted_sockets() -> Result<Vec<SeccompRule>, BackendError> {
    let rule = |argument, comparison, value| {
        SeccompCondition::new(argument, SeccompCmpArgLen::Dword, comparison, value)
            .and_then(|condition| SeccompRule::new(vec![condition]))
    };
    let not_unix = rule(0, SeccompCmpOp::Ne, libc::AF_UNIX as u64);
    let connected = [libc::SOCK_STREAM as u64, libc::SOCK_SEQPACKET as u64];
    let types = (0..=TYPE).filter(|kind| !connected.contains(kind));
    let not_connected = types.map(|kind| rule(1, SeccompCmpOp::MaskedEq(TYPE), kind));
    iter::once(not_unix).chain(not_connected).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOW: u32 = 0x7fff_0000;
    const EPERM: u32 = 0x0005_0001;
    const KILL: u32 = 0x8000_0000;

    /// A filter as the programs of one kind meet it.
    struct Filter {
        program: BpfProgram,
        architecture: u32,
        /// Added to the number of every call.
        added: i64,
        calls: Calls,
        /// sendto, sendmsg, recvfrom, recvmsg.
        messages: [i64; 4],
    }

    impl Filter {
        fn run(&self, call: i64, arguments: [u64; 6]) -> u32 {
            run(
                &self.program,
                call | self.added,
                self.architecture,
                arguments,
            )
        }
    }

    fn filters(allow_network: bool) -> [Filter; 3] {
        let x86 = |added| Filter {
            program: program(TargetArch::x86_64, allow_network).unwrap(),
            architecture: 0xc000_003e,
            added,
            calls: X86_64,
            messages: [44, 46, 45, 47],
        };
        let arm = Filter {
            program: program(TargetArch::aarch64, allow_network).unwrap(),
            architecture: 0xc000_00b7,
            added: 0,
            calls: AARCH64,
            messages: [206, 211, 207, 212],
        };
        [x86(0), x86(X32), arm]
    }

    /// Runs a program like the kernel does, on the bytes of a `struct seccomp_data`.
    fn run(program: &BpfProgram, call: i64, architecture: u32, arguments: [u64; 6]) -> u32 {
        let mut data = vec![];
        data.extend((call as u32).to_le_bytes());
        data.extend(architecture.to_le_bytes());
        data.extend(0xdead_beef_dead_beef_u64.to_le_bytes());
        data.extend(arguments.iter().flat_map(|argument| argument.to_le_bytes()));

        let (mut accumulator, mut at) = (0_u32, 0);
        loop {
            let step = &program[at];
            at += 1;
            let mut jump = |condition: bool| {
                at += usize::from(if condition { step.jt } else { step.jf });
            };
            match step.code {
                0x20 => {
                    let start = step.k as usize;
                    accumulator = u32::from_le_bytes(data[start..start + 4].try_into().unwrap());
                }
                0x54 => accumulator &= step.k,
                0x05 => at += step.k as usize,
                0x15 => jump(accumulator == step.k),
                0x25 => jump(accumulator > step.k),
                0x35 => jump(accumulator >= step.k),
                0x06 => return step.k,
                other => panic!("the instruction {other:#x} is not known here"),
            }
        }
    }

    #[test]
    fn the_numbers_are_those_of_the_system() {
        let calls = match std::env::consts::ARCH {
            "x86_64" => X86_64,
            _ => AARCH64,
        };
        assert_eq!(
            calls.keys,
            [libc::SYS_add_key, libc::SYS_request_key, libc::SYS_keyctl]
        );
        let connections = [
            libc::SYS_connect,
            libc::SYS_bind,
            libc::SYS_listen,
            libc::SYS_accept,
            libc::SYS_accept4,
            libc::SYS_io_uring_setup,
            libc::SYS_io_uring_enter,
            libc::SYS_io_uring_register,
        ];
        assert_eq!(calls.connections, connections);
        assert_eq!(calls.sockets, [libc::SYS_socket, libc::SYS_socketpair]);
    }

    #[test]
    fn only_unix_sockets_with_a_connection_are_allowed() {
        // Close on exec, not blocking, and both.
        const FLAGS: [u64; 4] = [0, 0o2_000_000, 0o4_000, 0o2_004_000];
        // The kernel does not look at the upper halves.
        const UPPER: [u64; 3] = [0, 1 << 32, 0xffff_ffff << 32];
        for filter in filters(false) {
            for family in 0..64 {
                for kind in 0..=TYPE {
                    let allowed = family == 1 && (kind == 1 || kind == 5);
                    let expected = if allowed { ALLOW } else { EPERM };
                    for flags in FLAGS {
                        for upper in UPPER {
                            let arguments = [family | upper, kind | flags | upper, 0, 0, 0, 0];
                            for call in filter.calls.sockets {
                                let result = filter.run(call, arguments);
                                assert_eq!(result, expected, "{call} {arguments:x?}");
                            }
                        }
                    }
                }
            }
            for family in [u64::MAX, 0xffff_ffff, 1 << 32, 1 << 31 | 1, 0x101] {
                let result = filter.run(filter.calls.sockets[0], [family, 1, 0, 0, 0, 0]);
                assert_eq!(result, EPERM, "{family:x}");
            }
        }
    }

    #[test]
    fn what_is_refused_is_refused_with_any_arguments() {
        for allow_network in [false, true] {
            for filter in filters(allow_network) {
                let mut refused = filter.calls.keys.to_vec();
                if !allow_network {
                    refused.extend(filter.calls.connections);
                }
                for call in refused {
                    for arguments in [[0; 6], [1; 6], [u64::MAX; 6]] {
                        assert_eq!(filter.run(call, arguments), EPERM, "{call}");
                    }
                }
            }
        }
    }

    #[test]
    fn all_other_calls_are_allowed() {
        // With these arguments a socket would be refused.
        const ARGUMENTS: [u64; 6] = [2; 6];
        for allow_network in [false, true] {
            for filter in filters(allow_network) {
                let calls = &filter.calls;
                let refused = |call: &i64| {
                    let network = calls.sockets.contains(call) || calls.connections.contains(call);
                    calls.keys.contains(call) || (network && !allow_network)
                };
                for call in (0..1000).filter(|call| !refused(call)) {
                    assert_eq!(filter.run(call, ARGUMENTS), ALLOW, "{call}");
                }
                assert!(!filter.messages.iter().any(refused));
            }
        }
    }

    #[test]
    fn a_program_for_another_architecture_is_killed() {
        let known = filters(false).map(|filter| filter.architecture);
        // i386, 32-bit Arm, 64-bit RISC-V, and the known ones without one of their flags.
        let foreign = [
            0x4000_0003,
            0x4000_0028,
            0xc000_00f3,
            0x8000_003e,
            0x4000_00b7,
            0,
        ];
        for filter in filters(false).into_iter().chain(filters(true)) {
            for architecture in known.into_iter().chain(foreign) {
                let calls = [0, filter.calls.sockets[0], filter.calls.keys[0], 359, X32];
                for call in calls
                    .into_iter()
                    .filter(|_| architecture != filter.architecture)
                {
                    let result = run(&filter.program, call, architecture, [1; 6]);
                    assert_eq!(result, KILL, "{architecture:#x} {call}");
                }
            }
        }
        assert!(program(TargetArch::riscv64, false).is_err());
    }
}
