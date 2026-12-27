//! Sockets of a console whose cable is not plugged in. They exist and take what titles send,
//! but nothing ever arrives, and nothing reaches the host's network.

use super::title_exports::{Guest, word_argument};
use super::*;

const XAM: &str = "xam.xex";
const SOCKET_ERROR: u64 = 0xFFFF_FFFF;
const DATAGRAM: u32 = 2;

const WSA_IO_PENDING: u32 = 997;
const WSAENOTSOCK: u32 = 10038;
const WSAEWOULDBLOCK: u32 = 10035;
const WSAENETUNREACH: u32 = 10051;
const WSAENOTCONN: u32 = 10057;

/// How long a call that would wait forever keeps the thread before it gives up.
const WAIT: Duration = Duration::from_millis(100);

#[derive(Clone, Default)]
pub(super) struct Socket {
    kind: u32,
    /// What it was bound to, as a `sockaddr_in`.
    address: [u8; 16],
    non_blocking: bool,
    /// By level and name.
    options: HashMap<(u32, u32), u32>,
}

/// What a socket call gets besides its arguments.
struct Call<'a> {
    guest: &'a Guest,
    process: u32,
    args: &'a [u64],
}

impl Call<'_> {
    fn word(&self, index: usize) -> u32 {
        word_argument(self.args, index)
    }
}

/// The outcome: a result, a Winsock error, or that error after a while.
enum Answer {
    Done(u32),
    Failed(u32),
    NothingArrived(u32),
}

/// The length and the bytes of `count` WSABUFs, of which only the length matters.
fn buffers_length(call: &Call, buffers: u32, count: u32) -> Result<u32, NtStatus> {
    let mut length = 0_u32;
    for index in 0..count.min(64) {
        length = length.wrapping_add(call.guest.word(call.process, buffers + index * 8)?);
    }
    Ok(length)
}

fn nothing(socket: &Socket) -> Answer {
    if socket.non_blocking {
        Answer::Failed(WSAEWOULDBLOCK)
    } else {
        Answer::NothingArrived(WSAEWOULDBLOCK)
    }
}

fn sent(socket: &Socket, length: u32) -> Answer {
    if socket.kind == DATAGRAM {
        Answer::Done(length)
    } else {
        Answer::Failed(WSAENOTCONN)
    }
}

type SocketCall = fn(&Call, &mut Socket) -> Result<Answer, NtStatus>;

/// The calls on one socket, whose handle is the second argument.
const CALLS: [(&str, SocketCall); 15] = [
    // (caller, socket, command, value*)
    ("NetDll_ioctlsocket", |call, socket| {
        const FIONBIO: u32 = 0x8004_667E;
        const FIONREAD: u32 = 0x4004_667F;
        match call.word(2) {
            FIONBIO => socket.non_blocking = call.guest.word(call.process, call.word(3))? != 0,
            FIONREAD => call.guest.put(call.process, call.word(3), 0)?,
            _ => {}
        }
        Ok(Answer::Done(0))
    }),
    // (caller, socket, level, option, value*, length)
    ("NetDll_setsockopt", |call, socket| {
        if call.word(5) >= 4 {
            let value = call.guest.word(call.process, call.word(4))?;
            socket.options.insert((call.word(2), call.word(3)), value);
        }
        Ok(Answer::Done(0))
    }),
    // (caller, socket, level, option, value*, length*)
    ("NetDll_getsockopt", |call, socket| {
        const SOL_SOCKET: u32 = 0xFFFF;
        const SO_SNDBUF: u32 = 0x1001;
        const SO_RCVBUF: u32 = 0x1002;
        const SO_TYPE: u32 = 0x1008;
        let option = (call.word(2), call.word(3));
        let value = match socket.options.get(&option) {
            Some(value) => *value,
            None => match option {
                (SOL_SOCKET, SO_SNDBUF | SO_RCVBUF) => 0x4000,
                (SOL_SOCKET, SO_TYPE) => socket.kind,
                _ => 0,
            },
        };
        let length = call.guest.word(call.process, call.word(5))?;
        if length >= 4 {
            call.guest.put(call.process, call.word(4), value)?;
            call.guest.put(call.process, call.word(5), 4)?;
        }
        Ok(Answer::Done(0))
    }),
    // (caller, socket, address*, length)
    ("NetDll_bind", |call, socket| {
        let bytes = call.guest.read(call.process, call.word(2), 16)?;
        socket.address.copy_from_slice(&bytes);
        if socket.address[2..4] == [0; 2] {
            // No port was asked for: any one.
            socket.address[2..4].copy_from_slice(&49_152_u16.to_be_bytes());
        }
        Ok(Answer::Done(0))
    }),
    // (caller, socket, address*, length*)
    ("NetDll_getsockname", |call, socket| {
        call.guest
            .write(call.process, call.word(2), &socket.address)?;
        call.guest.put(call.process, call.word(3), 16)?;
        Ok(Answer::Done(0))
    }),
    ("NetDll_connect", |_, socket| {
        Ok(if socket.kind == DATAGRAM {
            Answer::Done(0)
        } else {
            Answer::Failed(WSAENETUNREACH)
        })
    }),
    ("NetDll_listen", |_, _| Ok(Answer::Done(0))),
    ("NetDll_shutdown", |_, _| Ok(Answer::Done(0))),
    ("NetDll_accept", |_, socket| Ok(nothing(socket))),
    ("NetDll_recv", |_, socket| Ok(nothing(socket))),
    ("NetDll_recvfrom", |_, socket| Ok(nothing(socket))),
    // (caller, socket, buffers*, count, received*, flags*, from*, from_length*, overlapped*)
    ("NetDll_WSARecvFrom", |call, socket| {
        Ok(if call.word(8) != 0 {
            Answer::Failed(WSA_IO_PENDING)
        } else {
            nothing(socket)
        })
    }),
    // (caller, socket, buffer*, length, flags)
    ("NetDll_send", |call, socket| Ok(sent(socket, call.word(3)))),
    ("NetDll_sendto", |call, socket| {
        Ok(sent(socket, call.word(3)))
    }),
    // (caller, socket, buffers*, count, sent*, flags, to*, to_length, overlapped*)
    ("NetDll_WSASendTo", |call, socket| {
        let length = buffers_length(call, call.word(2), call.word(3))?;
        Ok(match sent(socket, length) {
            Answer::Done(length) => {
                call.guest.put(call.process, call.word(4), length)?;
                let overlapped = call.word(8);
                if overlapped != 0 {
                    call.guest.put(call.process, overlapped, 0)?;
                    call.guest.put(call.process, overlapped + 4, length)?;
                }
                Answer::Done(0)
            }
            other => other,
        })
    }),
];

impl KernelRuntime {
    pub(super) fn register_sockets(&self) -> Result<(), KernelError> {
        let (net, objects) = (self.net_state.clone(), self.objects.clone());
        // (caller, family, type, protocol)
        self.bind_title_export(XAM, "NetDll_socket", move |_, args| {
            // The handle is one of the kernel, so that no other object gets it.
            let handle = objects
                .create_event(true, false, None)
                .map_err(kernel_error_status)?;
            let mut address = [0; 16];
            address[1] = word_argument(args, 1) as u8;
            let socket = Socket {
                kind: word_argument(args, 2),
                address,
                ..Socket::default()
            };
            let mut net = net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            net.sockets.insert(handle, socket);
            Ok(u64::from(handle))
        })?;
        let (net, objects) = (self.net_state.clone(), self.objects.clone());
        self.bind_title_export(XAM, "NetDll_closesocket", move |_, args| {
            let handle = word_argument(args, 1);
            let mut net = net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            if net.sockets.remove(&handle).is_none() {
                net.last_error = WSAENOTSOCK;
                return Ok(SOCKET_ERROR);
            }
            let _ = objects.close(handle);
            Ok(0)
        })?;
        for (name, action) in CALLS {
            let (net, guest) = (self.net_state.clone(), Guest(self.processes.clone()));
            let (waits, objects) = (self.cooperative.clone(), self.objects.clone());
            self.bind_title_export(XAM, name, move |context, args| {
                let mut net = net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
                let Some(socket) = net.sockets.get_mut(&word_argument(args, 1)) else {
                    net.last_error = WSAENOTSOCK;
                    return Ok(SOCKET_ERROR);
                };
                let call = Call {
                    guest: &guest,
                    process: context.process_id,
                    args,
                };
                let error = match action(&call, socket)? {
                    Answer::Done(value) => {
                        if name == "NetDll_WSASendTo" && call.word(8) != 0 {
                            let event = guest.word(context.process_id, call.word(8) + 16)?;
                            let _ = objects.set_event(event);
                        }
                        return Ok(u64::from(value));
                    }
                    Answer::Failed(error) => error,
                    Answer::NothingArrived(error) => {
                        if waits.active() {
                            waits.sleep(context.thread_id, WAIT);
                        }
                        error
                    }
                };
                net.last_error = error;
                Ok(SOCKET_ERROR)
            })?;
        }
        let (guest, waits) = (Guest(self.processes.clone()), self.cooperative.clone());
        // (caller, count, readable*, writable*, failed*, timeout*): sockets can always send.
        self.bind_title_export(XAM, "NetDll_select", move |context, args| {
            let process = context.process_id;
            let [readable, writable, failed, timeout] =
                std::array::from_fn(|index| word_argument(args, index + 2));
            let ready = if writable == 0 {
                0
            } else {
                guest.word(process, writable)?
            };
            let time = if timeout == 0 {
                WAIT
            } else {
                Duration::from_secs(u64::from(guest.word(process, timeout)?))
                    + Duration::from_micros(u64::from(guest.word(process, timeout + 4)?))
            };
            let waits_for_nothing = ready == 0 && !time.is_zero() && waits.active();
            if waits_for_nothing && !waits.sleep(context.thread_id, time) {
                // Asked again later: the sets must still be the title's.
                return Ok(0);
            }
            guest.put(process, readable, 0)?;
            guest.put(process, failed, 0)?;
            Ok(u64::from(ready))
        })?;
        let guest = Guest(self.processes.clone());
        // (socket, set*)
        self.bind_title_export(XAM, "NetDll___WSAFDIsSet", move |context, args| {
            let (socket, set) = (word_argument(args, 0), word_argument(args, 1));
            let count = guest.word(context.process_id, set)?.min(64);
            for index in 1..=count {
                if guest.word(context.process_id, set + index * 4)? == socket {
                    return Ok(1);
                }
            }
            Ok(0)
        })?;
        let net = self.net_state.clone();
        self.bind_title_export(XAM, "NetDll_WSAGetLastError", move |_, _| {
            let net = net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            Ok(u64::from(net.last_error))
        })?;
        let net = self.net_state.clone();
        self.bind_title_export(XAM, "NetDll_WSASetLastError", move |_, args| {
            let mut net = net.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            net.last_error = word_argument(args, 0);
            Ok(0)
        })?;
        let objects = self.objects.clone();
        self.bind_title_export(XAM, "NetDll_WSACreateEvent", move |_, _| {
            objects
                .create_event(true, false, None)
                .map(u64::from)
                .map_err(kernel_error_status)
        })?;
        type EventCall = fn(&ObjectTable, Handle) -> bool;
        let calls: [(&str, EventCall); 3] = [
            ("NetDll_WSACloseEvent", |objects, event| {
                objects.close(event).is_ok()
            }),
            ("NetDll_WSASetEvent", |objects, event| {
                objects.set_event(event).is_ok()
            }),
            ("NetDll_WSAResetEvent", |objects, event| {
                objects.reset_event(event).is_ok()
            }),
        ];
        for (name, action) in calls {
            let objects = self.objects.clone();
            self.bind_title_export(XAM, name, move |_, args| {
                Ok(u64::from(action(&objects, word_argument(args, 0))))
            })?;
        }
        Ok(())
    }
}
