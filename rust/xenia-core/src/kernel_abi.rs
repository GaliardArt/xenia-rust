//! Guest-memory ABI layouts for the Xbox 360 kernel object manager.
//!
//! Layouts are serialized explicitly because guest fields are big-endian and
//! host alignment must never affect guest-visible structure sizes.

pub const GUEST_DISPATCH_HEADER_SIZE: usize = 0x10;
pub const GUEST_OBJECT_HEADER_SIZE: usize = 0x10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum GuestObjectType {
    EventNotification = 0x00,
    EventSynchronization = 0x01,
    Mutant = 0x02,
    Process = 0x03,
    Queue = 0x04,
    Semaphore = 0x05,
    Thread = 0x06,
    TimerNotification = 0x08,
    TimerSynchronization = 0x09,
    Apc = 0x12,
    Dpc = 0x13,
    DeviceQueue = 0x14,
    EventPair = 0x15,
    Interrupt = 0x16,
    Profile = 0x17,
    Undefined = 0xFF,
}

impl GuestObjectType {
    pub fn from_raw(value: u8) -> Option<Self> {
        Some(match value {
            0x00 => Self::EventNotification,
            0x01 => Self::EventSynchronization,
            0x02 => Self::Mutant,
            0x03 => Self::Process,
            0x04 => Self::Queue,
            0x05 => Self::Semaphore,
            0x06 => Self::Thread,
            0x08 => Self::TimerNotification,
            0x09 => Self::TimerSynchronization,
            0x12 => Self::Apc,
            0x13 => Self::Dpc,
            0x14 => Self::DeviceQueue,
            0x15 => Self::EventPair,
            0x16 => Self::Interrupt,
            0x17 => Self::Profile,
            0xFF => Self::Undefined,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KernelAbiError {
    BufferTooSmall { expected: usize, actual: usize },
}

/// Xbox 360 X_DISPATCH_HEADER, exactly 0x10 bytes.
///
/// The first four bytes are four independent one-byte fields. Their semantic
/// names overlap in the original C union and are interpreted by object type.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestDispatcherHeader {
    pub object_type: u8,
    pub flags: u8,
    pub size_or_hand: u8,
    pub inserted_or_debug_active: u8,
    pub signal_state: i32,
    pub wait_list_forward: u32,
    pub wait_list_backward: u32,
}

impl GuestDispatcherHeader {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_DISPATCH_HEADER_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_DISPATCH_HEADER_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            object_type: bytes[0],
            flags: bytes[1],
            size_or_hand: bytes[2],
            inserted_or_debug_active: bytes[3],
            signal_state: i32::from_be_bytes(bytes[4..8].try_into().expect("fixed slice")),
            wait_list_forward: u32::from_be_bytes(bytes[8..12].try_into().expect("fixed slice")),
            wait_list_backward: u32::from_be_bytes(bytes[12..16].try_into().expect("fixed slice")),
        })
    }

    pub fn encode(self) -> [u8; GUEST_DISPATCH_HEADER_SIZE] {
        let mut bytes = [0; GUEST_DISPATCH_HEADER_SIZE];
        bytes[0] = self.object_type;
        bytes[1] = self.flags;
        bytes[2] = self.size_or_hand;
        bytes[3] = self.inserted_or_debug_active;
        bytes[4..8].copy_from_slice(&self.signal_state.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.wait_list_forward.to_be_bytes());
        bytes[12..16].copy_from_slice(&self.wait_list_backward.to_be_bytes());
        bytes
    }

    pub fn known_object_type(self) -> Option<GuestObjectType> {
        GuestObjectType::from_raw(self.object_type)
    }
}

/// Xbox 360 X_OBJECT_HEADER, exactly 0x10 bytes. The final byte is structure
/// padding after the signed 8-bit hash index and is preserved on round-trip.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GuestObjectHeader {
    pub pointer_count: i32,
    pub handle_count: i32,
    pub object_type_pointer: u32,
    pub flags: i16,
    pub hash_index: i8,
    pub padding: u8,
}

impl GuestObjectHeader {
    pub fn decode(bytes: &[u8]) -> Result<Self, KernelAbiError> {
        if bytes.len() < GUEST_OBJECT_HEADER_SIZE {
            return Err(KernelAbiError::BufferTooSmall {
                expected: GUEST_OBJECT_HEADER_SIZE,
                actual: bytes.len(),
            });
        }
        Ok(Self {
            pointer_count: i32::from_be_bytes(bytes[0..4].try_into().expect("fixed slice")),
            handle_count: i32::from_be_bytes(bytes[4..8].try_into().expect("fixed slice")),
            object_type_pointer: u32::from_be_bytes(bytes[8..12].try_into().expect("fixed slice")),
            flags: i16::from_be_bytes(bytes[12..14].try_into().expect("fixed slice")),
            hash_index: bytes[14] as i8,
            padding: bytes[15],
        })
    }

    pub fn encode(self) -> [u8; GUEST_OBJECT_HEADER_SIZE] {
        let mut bytes = [0; GUEST_OBJECT_HEADER_SIZE];
        bytes[0..4].copy_from_slice(&self.pointer_count.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.handle_count.to_be_bytes());
        bytes[8..12].copy_from_slice(&self.object_type_pointer.to_be_bytes());
        bytes[12..14].copy_from_slice(&self.flags.to_be_bytes());
        bytes[14] = self.hash_index as u8;
        bytes[15] = self.padding;
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatcher_header_round_trips_guest_big_endian_fields() {
        let header = GuestDispatcherHeader {
            object_type: GuestObjectType::EventNotification as u8,
            flags: 0xA5,
            size_or_hand: 0x10,
            inserted_or_debug_active: 0x01,
            signal_state: -2,
            wait_list_forward: 0x8200_1234,
            wait_list_backward: 0x8300_5678,
        };
        let bytes = header.encode();
        assert_eq!(&bytes[4..8], &(-2i32).to_be_bytes());
        assert_eq!(&bytes[8..12], &0x8200_1234u32.to_be_bytes());
        assert_eq!(GuestDispatcherHeader::decode(&bytes), Ok(header));
        assert_eq!(
            header.known_object_type(),
            Some(GuestObjectType::EventNotification)
        );
    }

    #[test]
    fn object_header_round_trips_signed_and_unsigned_fields() {
        let header = GuestObjectHeader {
            pointer_count: -1,
            handle_count: 3,
            object_type_pointer: 0x8200_ABCD,
            flags: -2,
            hash_index: -7,
            padding: 0x5A,
        };
        let bytes = header.encode();
        assert_eq!(&bytes[0..4], &(-1i32).to_be_bytes());
        assert_eq!(GuestObjectHeader::decode(&bytes), Ok(header));
    }

    #[test]
    fn abi_decoders_reject_short_guest_buffers() {
        assert_eq!(
            GuestDispatcherHeader::decode(&[0; 15]),
            Err(KernelAbiError::BufferTooSmall {
                expected: 16,
                actual: 15
            })
        );
        assert_eq!(
            GuestObjectHeader::decode(&[0; 8]),
            Err(KernelAbiError::BufferTooSmall {
                expected: 16,
                actual: 8
            })
        );
    }

    #[test]
    fn dispatcher_header_preserves_unknown_type_values() {
        let header = GuestDispatcherHeader {
            object_type: 0xFE,
            ..GuestDispatcherHeader::default()
        };
        assert_eq!(header.known_object_type(), None);
        assert_eq!(GuestDispatcherHeader::decode(&header.encode()), Ok(header));
    }
}
