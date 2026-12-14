use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn, ARM64_PAGE_MASK};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::{MigDecoder, PortDisposition};
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MachVmRoutine, MigSubsystemId, VmMapRoutine};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct VmSubsystem;

impl VmSubsystem {
    fn handle_allocate(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 52 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 44 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let Some(map) = process.vm_map else {
            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
        };
        let mut address = request.quad(32)?;
        let size = request.quad(40)?;
        let flags = request.word(48)?;
        let error = unsafe {
            map(
                process.host_context,
                &mut address,
                size,
                ARM64_PAGE_MASK,
                flags,
                3,
            )
        };
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, error);
        let size = if error == KernReturn::Success.code() {
            MigEncoder::write_quad(&mut reply, 36, address);
            44
        } else {
            36
        };
        Some(MigReply::Buffer {
            bytes: reply,
            size,
            complex: false,
        })
    }

    fn handle_deallocate(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 48 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 36 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let Some(deallocate) = process.vm_deallocate else {
            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
        };
        let error = unsafe { deallocate(process.host_context, request.quad(32)?, request.quad(40)?) };
        Some(MigReply::success_scalar(error))
    }

    fn handle_protect(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 56 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 36 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let Some(protect) = process.vm_protect else {
            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
        };
        let error = unsafe {
            protect(
                process.host_context,
                request.quad(32)?,
                request.quad(40)?,
                request.word(48)?,
                request.word(52)?,
            )
        };
        Some(MigReply::success_scalar(error))
    }

    fn handle_write(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 64
            || !request.is_complex()
            || request.word(24)? != 1
            || !request.has_ndr_at(44)
        {
            return None;
        }
        if rcv_cap < 36 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let ool = MigDecoder::parse_ool_descriptor(request, 28)?;
        let dst = request.quad(52)?;
        let len = request.word(60)?.min(ool.size) as usize;
        let error = if len == 0 {
            KernReturn::Success
        } else if len > 64 * 1024 * 1024 {
            KernReturn::InvalidAddress
        } else if let (Some(read), Some(write)) = (process.copy_in, process.copy_out) {
            let mut buf = vec![0u8; len.min(65536)];
            let mut copied = 0usize;
            let mut ok = true;
            while copied < len {
                let chunk = (len - copied).min(buf.len());
                if unsafe {
                    read(
                        process.host_context,
                        ool.address.wrapping_add(copied as u64),
                        buf.as_mut_ptr(),
                        chunk,
                    )
                } != 0
                    || unsafe {
                        write(
                            process.host_context,
                            dst.wrapping_add(copied as u64),
                            buf.as_ptr(),
                            chunk,
                        )
                    } != 0
                {
                    ok = false;
                    break;
                }
                copied += chunk;
            }
            if ok {
                KernReturn::Success
            } else {
                KernReturn::InvalidAddress
            }
        } else {
            KernReturn::InvalidAddress
        };
        Some(MigReply::kern_return(error))
    }

    fn handle_copy(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 56 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 36 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let src = request.quad(32)?;
        let size = request.quad(40)?;
        let dst = request.quad(48)?;
        let error = Self::copy_range(process, src, dst, size);
        Some(MigReply::kern_return(error))
    }

    fn handle_read_overwrite(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 56 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 44 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let src = request.quad(32)?;
        let size = request.quad(40)?;
        let dst = request.quad(48)?;
        let error = Self::copy_range(process, src, dst, size);
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, error.code());
        let reply_size = if error == KernReturn::Success {
            MigEncoder::write_quad(&mut reply, 36, size);
            44
        } else {
            36
        };
        Some(MigReply::Buffer {
            bytes: reply,
            size: reply_size,
            complex: false,
        })
    }

    fn copy_range(process: &Process, src: u64, dst: u64, size: u64) -> KernReturn {
        if size == 0 {
            return KernReturn::Success;
        }
        if size > 64 * 1024 * 1024 {
            return KernReturn::InvalidAddress;
        }
        let (Some(read), Some(write)) = (process.copy_in, process.copy_out) else {
            return KernReturn::InvalidAddress;
        };
        let total = size as usize;
        let mut buf = vec![0u8; total.min(65536)];
        let mut copied = 0usize;
        while copied < total {
            let chunk = (total - copied).min(buf.len());
            if unsafe {
                read(
                    process.host_context,
                    src.wrapping_add(copied as u64),
                    buf.as_mut_ptr(),
                    chunk,
                )
            } != 0
                || unsafe {
                    write(
                        process.host_context,
                        dst.wrapping_add(copied as u64),
                        buf.as_ptr(),
                        chunk,
                    )
                } != 0
            {
                return KernReturn::InvalidAddress;
            }
            copied += chunk;
        }
        KernReturn::Success
    }

    fn handle_map(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 100 || !request.is_complex() || request.word(24)? != 1 {
            return None;
        }
        if rcv_cap < 44 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let object_port = request.word(28)?;
        let memory_entry = if object_port == 0 {
            None
        } else {
            let Some(entry) = process
                .mach_hub
                .lookup_memory_entry_info(process.pid, object_port)
            else {
                return Some(MigReply::kern_return(KernReturn::InvalidArgument));
            };
            Some(entry)
        };
        let mut address = request.quad(48)?;
        let size = request.quad(56)?;
        let mask = request.quad(64)?;
        let flags = request.word(72)?;
        let entry_offset = request.quad(76)?;
        let copy_flag = request.word(84)? != 0;
        let current_protection = request.word(88)?;
        let maximum_protection = request.word(92)?;
        if current_protection & !maximum_protection != 0 {
            return None;
        }

        // Fast & live shared-FD mapping path (`CA::Render::Shmem` / `xpc_shmem_t`!)
        let error = if let (Some(entry), Some(map_file)) = (memory_entry, process.map_file) {
            if entry.fd >= 0 {
                let total_off = entry.base_offset.saturating_add(entry_offset);
                let aligned_off = total_off & !0x3fff;
                let sub_off = total_off & 0x3fff;
                let map_len = (size.saturating_add(sub_off).saturating_add(0x3fff)) & !0x3fff;
                let map_flags = if copy_flag || entry.immutable { 2 } else { 1 }; // 1 = MAP_SHARED, 2 = MAP_PRIVATE
                let user_flags = flags & 0x00ff_ffff;
                let is_fixed = (user_flags & 1) == 0; // VM_FLAGS_ANYWHERE == 1
                if !is_fixed {
                    let mut mapped_base = address;
                    let errno = unsafe {
                        map_file(
                            process.host_context,
                            &mut mapped_base,
                            map_len,
                            current_protection & 3,
                            map_flags,
                            entry.fd,
                            aligned_off,
                        )
                    };
                    if errno == 0 {
                        address = mapped_base + sub_off;
                        KernReturn::Success.code()
                    } else {
                        KernReturn::NoSpace.code()
                    }
                } else if let Some(vm_map) = process.vm_map {
                    let mut base_addr = address & !0x3fff;
                    let rc = unsafe {
                        vm_map(
                            process.host_context,
                            &mut base_addr,
                            map_len,
                            mask,
                            flags,
                            (current_protection & 3).max(1),
                        )
                    };
                    if rc == 0 {
                        #[cfg(unix)]
                        unsafe {
                            extern "C" {
                                fn mmap(
                                    addr: *mut std::ffi::c_void,
                                    len: usize,
                                    prot: i32,
                                    flags: i32,
                                    fd: i32,
                                    off: i64,
                                ) -> *mut std::ffi::c_void;
                                fn ftruncate(fd: i32, length: i64) -> i32;
                            }
                            const MAX_ENTRY_BACKING: u64 = 256 * 1024 * 1024;
                            let Some(required_end) = aligned_off.checked_add(map_len) else {
                                return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                            };
                            if required_end > MAX_ENTRY_BACKING {
                                return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                            }
                            if required_end > entry.size && ftruncate(entry.fd, required_end as i64) != 0 {
                                return Some(MigReply::kern_return(KernReturn::InvalidArgument));
                            }
                            let host_flags =
                                (if map_flags == 1 { 0x01 } else { 0x02 }) | 0x10; // MAP_SHARED/PRIVATE | MAP_FIXED
                            let ptr = mmap(
                                base_addr as *mut std::ffi::c_void,
                                map_len as usize,
                                (current_protection & 3) as i32,
                                host_flags,
                                entry.fd,
                                aligned_off as i64,
                            );
                            if !ptr.is_null() && (ptr as isize) != -1 {
                                address = base_addr + sub_off;
                                KernReturn::Success.code()
                            } else {
                                KernReturn::InvalidAddress.code()
                            }
                        }
                        #[cfg(not(unix))]
                        {
                            KernReturn::NotSupported.code()
                        }
                    } else {
                        rc
                    }
                } else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                }
            } else {
                u32::MAX
            }
        } else {
            u32::MAX
        };

        let error = if error != u32::MAX {
            error
        } else {
            let Some(map) = process.vm_map else {
                return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
            };
            let rc = unsafe {
                map(
                    process.host_context,
                    &mut address,
                    size,
                    mask,
                    flags,
                    if memory_entry.is_some() {
                        current_protection | 2
                    } else {
                        current_protection
                    },
                )
            };
            if rc == KernReturn::Success.code() {
                if let Some(entry) = memory_entry {
                    if entry.src_addr != 0 && entry_offset < entry.size {
                        let copy_len = size.min(entry.size - entry_offset) as usize;
                        if copy_len > 0 && copy_len <= 64 * 1024 * 1024 {
                            if let (Some(read), Some(write)) = (process.copy_in, process.copy_out) {
                                let mut buf = vec![0u8; copy_len.min(65536)];
                                let mut copied = 0usize;
                                while copied < copy_len {
                                    let chunk = (copy_len - copied).min(buf.len());
                                    if unsafe {
                                        read(
                                            process.host_context,
                                            entry.src_addr + entry_offset + copied as u64,
                                            buf.as_mut_ptr(),
                                            chunk,
                                        )
                                    } != 0
                                    {
                                        break;
                                    }
                                    if unsafe {
                                        write(
                                            process.host_context,
                                            address + copied as u64,
                                            buf.as_ptr(),
                                            chunk,
                                        )
                                    } != 0
                                    {
                                        break;
                                    }
                                    copied += chunk;
                                }
                            }
                        }
                    }
                }
            }
            rc
        };
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, error);
        let size = if error == KernReturn::Success.code() {
            MigEncoder::write_quad(&mut reply, 36, address);
            44
        } else {
            36
        };
        Some(MigReply::Buffer {
            bytes: reply,
            size,
            complex: false,
        })
    }

    fn handle_make_memory_entry(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 68
            || !request.is_complex()
            || request.word(24)? != 1
            || !request.has_ndr_at(40)
        {
            return None;
        }
        if rcv_cap < 56 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let parent_port = request.word(28)?;
        let req_size = request.quad(48)?;
        let req_offset = request.quad(56)?;
        let permission = request.word(64)?;
        let Some((entry_port, actual_size)) = process.mach_hub.create_memory_entry_full(
            process,
            req_size,
            req_offset,
            permission,
            parent_port,
        ) else {
            return Some(MigReply::kern_return(KernReturn::NoSpace));
        };
        let mut reply = [0u8; 72];
        MigEncoder::write_word(&mut reply, 24, 1);
        MigEncoder::write_port_descriptor(&mut reply, 28, entry_port, PortDisposition::MoveSend);
        MigEncoder::write_ndr(&mut reply, 40);
        MigEncoder::write_quad(&mut reply, 48, actual_size);
        Some(MigReply::Buffer {
            bytes: reply,
            size: 56,
            complex: true,
        })
    }

    fn handle_remap(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 92
            || !request.is_complex()
            || request.word(24)? != 1
            || request.word(28)? != IdentityPort::Task.raw()
            || request.word(32)? != 0
            || request.word(36)? != PortDisposition::CopySend.descriptor_word()
            || !request.has_ndr_at(40)
        {
            return None;
        }
        if rcv_cap < 52 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let Some(remap) = process.vm_remap else {
            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
        };
        let mut address = request.quad(48)?;
        let mut current = 0;
        let mut maximum = 0;
        let error = unsafe {
            remap(
                process.host_context,
                &mut address,
                request.quad(56)?,
                request.quad(64)?,
                request.word(72)?,
                request.quad(76)?,
                request.word(84)?,
                &mut current,
                &mut maximum,
                request.word(88)?,
            )
        };
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, error);
        let size = if error == KernReturn::Success.code() {
            MigEncoder::write_quad(&mut reply, 36, address);
            MigEncoder::write_word(&mut reply, 44, current);
            MigEncoder::write_word(&mut reply, 48, maximum);
            52
        } else {
            36
        };
        Some(MigReply::Buffer {
            bytes: reply,
            size,
            complex: false,
        })
    }

    fn handle_page_query(rcv_cap: u32, request: &MachMessage<'_>) -> Option<MigReply> {
        if request.size != 40 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 44 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        // VM_PAGE_QUERY_PAGE_PRESENT (0x1) | VM_PAGE_QUERY_PAGE_REF (0x4)
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, 0x5);
        MigEncoder::write_word(&mut reply, 40, 1);
        Some(MigReply::Buffer {
            bytes: reply,
            size: 44,
            complex: false,
        })
    }

    fn handle_purgable_control(rcv_cap: u32, request: &MachMessage<'_>) -> Option<MigReply> {
        if request.size != 48 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 40 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, KernReturn::Success.code());
        MigEncoder::write_word(&mut reply, 36, 0);
        Some(MigReply::Buffer {
            bytes: reply,
            size: 40,
            complex: false,
        })
    }

    fn handle_reallocate(
        process: &Process,
        rcv_cap: u32,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.size != 80 || request.is_complex() || !request.has_ndr_at(24) {
            return None;
        }
        if rcv_cap < 44 {
            return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
        }
        let Some(reallocate) = process.vm_reallocate else {
            return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
        };
        let source = request.quad(32)?;
        let source_size = request.quad(40)?;
        let mut destination = request.quad(48)?;
        let error = unsafe {
            reallocate(
                process.host_context,
                source,
                source_size,
                &mut destination,
                request.quad(56)?,
                request.quad(64)?,
                request.word(72)?,
                request.word(76)?,
            )
        };
        let mut reply = [0u8; 72];
        MigEncoder::write_ndr(&mut reply, 24);
        MigEncoder::write_word(&mut reply, 32, error);
        let size = if error == KernReturn::Success.code() {
            MigEncoder::write_quad(&mut reply, 36, destination);
            44
        } else {
            36
        };
        Some(MigReply::Buffer {
            bytes: reply,
            size,
            complex: false,
        })
    }
}

impl MigSubsystem for VmSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::MachVm.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        MachVmRoutine::from_raw(id).is_some() || VmMapRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != IdentityPort::Task.raw() {
            return None;
        }
        let rcv_cap = frame.arguments[6] as u32;
        if let Some(routine) = MachVmRoutine::from_raw(request.id) {
            return match routine {
                MachVmRoutine::Allocate => Self::handle_allocate(process, rcv_cap, request),
                MachVmRoutine::Deallocate => Self::handle_deallocate(process, rcv_cap, request),
                MachVmRoutine::Protect => Self::handle_protect(process, rcv_cap, request),
                MachVmRoutine::Inherit
                | MachVmRoutine::Msync
                | MachVmRoutine::BehaviorSet
                | MachVmRoutine::RangeCreate => {
                    if rcv_cap < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    Some(MigReply::kern_return(KernReturn::Success))
                }
                MachVmRoutine::Write => Self::handle_write(process, rcv_cap, request),
                MachVmRoutine::Copy => Self::handle_copy(process, rcv_cap, request),
                MachVmRoutine::ReadOverwrite => {
                    Self::handle_read_overwrite(process, rcv_cap, request)
                }
                MachVmRoutine::Map => Self::handle_map(process, rcv_cap, request),
                MachVmRoutine::PageQuery => Self::handle_page_query(rcv_cap, request),
                MachVmRoutine::MakeMemoryEntry => {
                    Self::handle_make_memory_entry(process, rcv_cap, request)
                }
                MachVmRoutine::Remap => Self::handle_remap(process, rcv_cap, request),
                MachVmRoutine::PurgableControl => Self::handle_purgable_control(rcv_cap, request),
                MachVmRoutine::Reallocate => Self::handle_reallocate(process, rcv_cap, request),
                MachVmRoutine::Read
                | MachVmRoutine::ReadList
                | MachVmRoutine::MachineAttribute
                | MachVmRoutine::RegionRecurse
                | MachVmRoutine::Region
                | MachVmRoutine::PageInfo
                | MachVmRoutine::PageRangeQuery
                | MachVmRoutine::RemapNew
                | MachVmRoutine::DeferredReclamationBufferAllocate
                | MachVmRoutine::DeferredReclamationBufferFlush
                | MachVmRoutine::DeferredReclamationBufferResize
                | MachVmRoutine::UpdatePointersWithRemoteTags
                | MachVmRoutine::DeferredReclamationBufferQuery => {
                    if rcv_cap < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    Some(MigReply::kern_return(KernReturn::NotSupported))
                }
            };
        }
        if let Some(routine) = VmMapRoutine::from_raw(request.id) {
            return match routine {
                VmMapRoutine::Allocate => Self::handle_allocate(process, rcv_cap, request),
                VmMapRoutine::Deallocate => Self::handle_deallocate(process, rcv_cap, request),
                VmMapRoutine::Protect => Self::handle_protect(process, rcv_cap, request),
                VmMapRoutine::Inherit | VmMapRoutine::Msync | VmMapRoutine::BehaviorSet => {
                    if rcv_cap < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    Some(MigReply::kern_return(KernReturn::Success))
                }
                VmMapRoutine::Write => Self::handle_write(process, rcv_cap, request),
                VmMapRoutine::Copy => Self::handle_copy(process, rcv_cap, request),
                VmMapRoutine::ReadOverwrite => {
                    Self::handle_read_overwrite(process, rcv_cap, request)
                }
                VmMapRoutine::Map | VmMapRoutine::Map64 => {
                    Self::handle_map(process, rcv_cap, request)
                }
                VmMapRoutine::PageQuery => Self::handle_page_query(rcv_cap, request),
                VmMapRoutine::MakeMemoryEntry | VmMapRoutine::MakeMemoryEntry64 => {
                    Self::handle_make_memory_entry(process, rcv_cap, request)
                }
                VmMapRoutine::Remap => Self::handle_remap(process, rcv_cap, request),
                VmMapRoutine::PurgableControl => Self::handle_purgable_control(rcv_cap, request),
                VmMapRoutine::Reallocate => Self::handle_reallocate(process, rcv_cap, request),
                VmMapRoutine::Region
                | VmMapRoutine::Read
                | VmMapRoutine::ReadList
                | VmMapRoutine::MachineAttribute
                | VmMapRoutine::TaskWire
                | VmMapRoutine::MachVmRegionInfo
                | VmMapRoutine::MappedPagesInfo
                | VmMapRoutine::RegionRecurse
                | VmMapRoutine::RegionRecurse64
                | VmMapRoutine::MachVmRegionInfo64
                | VmMapRoutine::Region64
                | VmMapRoutine::ExecLockdown
                | VmMapRoutine::RemapNew => {
                    if rcv_cap < 36 {
                        return Some(MigReply::msg_status(MachMsgReturn::RcvTooLarge));
                    }
                    Some(MigReply::kern_return(KernReturn::NotSupported))
                }
            };
        }
        None
    }
}
