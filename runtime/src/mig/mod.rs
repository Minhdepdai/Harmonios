pub mod decoder;
pub mod encoder;
pub mod ids;
pub mod interfaces;
pub mod message;
pub mod registry;

pub use decoder::{
    GuardedPortDescriptor, MachDescriptor, MigDecoder, OolDescriptor, OolPortsDescriptor,
    PortDescriptor, PortDisposition,
};
pub use encoder::MigEncoder;
pub use message::{MachMessage, MigReply, NDR};
pub use registry::{MigRegistry, MigSubsystem};

use std::sync::Arc;

pub fn default_registry() -> MigRegistry {
    let mut reg = MigRegistry::new();
    reg.register(Arc::new(interfaces::host::HostSubsystem));
    reg.register(Arc::new(interfaces::task::TaskSubsystem));
    reg.register(Arc::new(interfaces::thread_act::ThreadActSubsystem));
    reg.register(Arc::new(interfaces::vm::VmSubsystem));
    reg.register(Arc::new(interfaces::port::PortSubsystem));
    reg.register(Arc::new(interfaces::iokit::IOKitSubsystem));
    reg.register(Arc::new(interfaces::clock::ClockSubsystem));
    reg.register(Arc::new(interfaces::voucher::MachVoucherSubsystem));
    reg.register(Arc::new(interfaces::memory_entry::MemoryEntrySubsystem));
    reg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::darwin::abi::{IdentityPort, KernReturn, MachPortRight, Syscall};
    use crate::darwin::{Process, TrapFrame};
    use crate::mig::ids::*;
    use std::ffi::c_void;

    unsafe extern "C" fn test_read(
        ctx: *const c_void,
        addr: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let mem = &*(ctx as *const [u8; 4096]);
        let Some(end) = (addr as usize).checked_add(size) else {
            return 14;
        };
        let Some(slice) = mem.get(addr as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(slice.as_ptr(), out, size);
        0
    }

    unsafe extern "C" fn test_write(
        ctx: *const c_void,
        addr: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        let mem = &mut *(ctx as *mut [u8; 4096]);
        let Some(end) = (addr as usize).checked_add(size) else {
            return 14;
        };
        let Some(slice) = mem.get_mut(addr as usize..end) else {
            return 14;
        };
        std::ptr::copy_nonoverlapping(data, slice.as_mut_ptr(), size);
        0
    }

    fn read_u32(mem: &[u8], off: usize) -> u32 {
        u32::from_le_bytes(mem[off..off + 4].try_into().unwrap())
    }

    fn read_u64(mem: &[u8], off: usize) -> u64 {
        u64::from_le_bytes(mem[off..off + 8].try_into().unwrap())
    }

    fn send_mig(
        process: &Process,
        mem: &mut [u8; 4096],
        remote: u32,
        local: u32,
        id: u32,
        req_len: usize,
        complex: bool,
    ) -> u32 {
        let bits = if complex { 0x8000_1513 } else { 0x1513 };
        MigEncoder::write_header(mem, bits, req_len as u32, remote, local, 0, id);
        let mut frame = TrapFrame {
            number: Syscall::MachMsg2 as i64,
            arguments: [
                0,
                0x2_0000_0003,
                ((req_len as u64) << 32) | u64::from(bits),
                (u64::from(local) << 32) | u64::from(remote),
                u64::from(id) << 32,
                u64::from(local) << 32,
                1024,
                0,
            ],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame), "MIG id={id} not dispatched");
        frame.result[0] as u32
    }

    #[test]
    fn registry_registers_and_dispatches_subsystems() {
        let registry = default_registry();
        assert_eq!(registry.count(), 9);
    }

    #[test]
    fn ids_match_authoritative_apple_sdk_numbers() {
        // Verify previously misnumbered routines are fixed to exact XNU SDK IDs.
        assert_eq!(MachPortRoutine::AllocateName.raw(), 3203);
        assert_eq!(MachPortRoutine::Allocate.raw(), 3204);
        assert_eq!(MachPortRoutine::Destroy.raw(), 3205);
        assert_eq!(MachPortRoutine::Deallocate.raw(), 3206);
        assert_eq!(MachPortRoutine::SetMscount.raw(), 3210);
        assert_eq!(MachPortRoutine::InsertRight.raw(), 3214);
        assert_eq!(HostRoutine::RequestNotification.raw(), 217);
        assert_eq!(HostRoutine::CreateMachVoucher.raw(), 222);
        assert_eq!(MachVmRoutine::Copy.raw(), 4807);
        assert_eq!(MachVmRoutine::ReadOverwrite.raw(), 4808);
        assert_eq!(BootstrapStatus::NotPrivileged.code(), 1100);
        assert_eq!(BootstrapStatus::UnknownService.code(), 1102);

        // Spot-check routine name resolution across subsystems.
        assert_eq!(mig_routine_name(65), Some("mach_notify_port_deleted"));
        assert_eq!(mig_routine_name(202), Some("_host_page_size"));
        assert_eq!(mig_routine_name(222), Some("host_create_mach_voucher"));
        assert_eq!(mig_routine_name(1001), Some("clock_get_attributes"));
        assert_eq!(mig_routine_name(2889), Some("io_registry_entry_get_property_bin_buf"));
        assert_eq!(mig_routine_name(3204), Some("mach_port_allocate"));
        assert_eq!(mig_routine_name(3231), Some("mach_port_construct"));
        assert_eq!(mig_routine_name(3455), Some("mach_task_is_self"));
        assert_eq!(mig_routine_name(3604), Some("thread_set_state"));
        assert_eq!(mig_routine_name(3809), Some("vm_read_overwrite"));
        assert_eq!(mig_routine_name(4808), Some("mach_vm_read_overwrite"));
        assert_eq!(mig_routine_name(4900), Some("mach_memory_entry_purgable_control"));
        assert_eq!(mig_routine_name(5401), Some("mach_voucher_extract_attr_recipe"));
        assert_eq!(mig_routine_name(716_200), Some("mach_eventlink_create"));
        assert_eq!(mig_routine_name(0x4000_0324), Some("launchd_domain_lookup_endpoint"));
    }

    #[test]
    fn mig_codec_round_trips_all_lp64_descriptor_types() {
        let mut buf = [0u8; 256];
        let total_len = 28 + 12 + 16 + 16 + 16 + 16;
        MigEncoder::write_header(&mut buf, 0x8000_1513, total_len as u32, 0x103, 0x403, 0, 9999);
        MigEncoder::write_word(&mut buf, 24, 5); // 5 descriptors
        MigEncoder::write_port_descriptor(&mut buf, 28, 0x503, PortDisposition::MoveSend);
        MigEncoder::write_ool_descriptor(&mut buf, 40, 0x1000_2000, 4096, true, 1, false);
        MigEncoder::write_ool_descriptor(&mut buf, 56, 0x2000_3000, 512, false, 2, true);
        MigEncoder::write_ool_ports_descriptor(
            &mut buf,
            72,
            0x3000_4000,
            4,
            true,
            1,
            PortDisposition::CopySend,
        );
        MigEncoder::write_guarded_port_descriptor(
            &mut buf,
            88,
            0xdead_beef_cafe_babe,
            0x603,
            0x0001,
            PortDisposition::MoveReceive,
        );

        let msg = MachMessage::parse(&buf[..total_len]).unwrap();
        assert_eq!(MigDecoder::body_end_offset(&msg), Some(total_len));

        let (d0, next) = MigDecoder::parse_descriptor(&msg, 28).unwrap();
        assert_eq!(next, 40);
        assert_eq!(
            d0,
            MachDescriptor::Port(PortDescriptor {
                name: 0x503,
                disposition: PortDisposition::MoveSend.raw(),
            })
        );

        let (d1, next) = MigDecoder::parse_descriptor(&msg, 40).unwrap();
        assert_eq!(next, 56);
        assert_eq!(
            d1,
            MachDescriptor::Ool(OolDescriptor {
                address: 0x1000_2000,
                size: 4096,
                deallocate: true,
                copy: 1,
                volatile: false,
            })
        );

        let (d2, next) = MigDecoder::parse_descriptor(&msg, 56).unwrap();
        assert_eq!(next, 72);
        assert_eq!(
            d2,
            MachDescriptor::Ool(OolDescriptor {
                address: 0x2000_3000,
                size: 512,
                deallocate: false,
                copy: 2,
                volatile: true,
            })
        );

        let (d3, next) = MigDecoder::parse_descriptor(&msg, 72).unwrap();
        assert_eq!(next, 88);
        assert_eq!(
            d3,
            MachDescriptor::OolPorts(OolPortsDescriptor {
                address: 0x3000_4000,
                count: 4,
                deallocate: true,
                copy: 1,
                disposition: PortDisposition::CopySend.raw(),
            })
        );

        let (d4, next) = MigDecoder::parse_descriptor(&msg, 88).unwrap();
        assert_eq!(next, 104);
        assert_eq!(
            d4,
            MachDescriptor::GuardedPort(GuardedPortDescriptor {
                context: 0xdead_beef_cafe_babe,
                name: 0x603,
                flags: 0x0001,
                disposition: PortDisposition::MoveReceive.raw(),
            })
        );
    }

    #[test]
    fn mach_port_mig_lifecycle_allocate_guard_context_refs_and_destroy() {
        let mut process = Process::new(42, 1, 100);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Task.raw()));
        let local = process.ports.construct(0x1000).unwrap();

        // 1. mach_port_allocate (3204) -> receive right
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, MachPortRight::Receive.as_u32());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::Allocate.raw(),
                36,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        let port = read_u32(&mem, 36);
        assert!(process.ports.has_receive(port));

        // 2. mach_port_set_context (3229) with packed 44-byte arm64 layout
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        MigEncoder::write_quad(&mut mem, 36, 0x1122_3344_5566_7788);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::SetContext.raw(),
                44,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());

        // 3. mach_port_get_context (3228)
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::GetContext.raw(),
                36,
                false,
            ),
            0
        );
        assert_eq!(read_u64(&mem, 36), 0x1122_3344_5566_7788);

        // 4. mach_port_insert_right (3214) MAKE_SEND
        mem.fill(0);
        MigEncoder::write_word(&mut mem, 24, 1);
        MigEncoder::write_port_descriptor(&mut mem, 28, port, PortDisposition::MakeSend);
        MigEncoder::write_ndr(&mut mem, 40);
        MigEncoder::write_word(&mut mem, 48, port);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::InsertRight.raw(),
                52,
                true,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());

        // 5. mach_port_get_refs (3207) SEND == 1
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        MigEncoder::write_word(&mut mem, 36, MachPortRight::Send.as_u32());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::GetRefs.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 36), 1);

        // 6. mach_port_guard (3233), swap_guard (3238), unguard (3234)
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        MigEncoder::write_quad(&mut mem, 36, 0xaaaa);
        MigEncoder::write_word(&mut mem, 44, 1);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::Guard.raw(),
                48,
                false,
            ),
            0
        );
        assert_eq!(process.ports.guard(port), Some(0xaaaa));

        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        MigEncoder::write_quad(&mut mem, 36, 0xaaaa);
        MigEncoder::write_quad(&mut mem, 44, 0xbbbb);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::SwapGuard.raw(),
                52,
                false,
            ),
            0
        );
        assert_eq!(process.ports.guard(port), Some(0xbbbb));

        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        MigEncoder::write_quad(&mut mem, 36, 0xbbbb);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::Unguard.raw(),
                44,
                false,
            ),
            0
        );
        assert_eq!(process.ports.guard(port), None);

        // 7. mach_port_construct (3231) complex 60-byte request with OOL options
        mem.fill(0);
        // Place mach_port_options_t at guest offset 512: flags = MPO_QLIMIT | MPO_INSERT_SEND_RIGHT, qlimit = 42
        MigEncoder::write_word(&mut mem, 512, 0x12);
        MigEncoder::write_word(&mut mem, 516, 42);
        MigEncoder::write_word(&mut mem, 24, 1);
        MigEncoder::write_ool_descriptor(&mut mem, 28, 512, 24, false, 0, false);
        MigEncoder::write_ndr(&mut mem, 44);
        MigEncoder::write_quad(&mut mem, 52, 0x9999);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::Construct.raw(),
                60,
                true,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        let constructed = read_u32(&mem, 36);
        assert_eq!(process.ports.queue_limit(constructed), Ok(42));
        assert_eq!(process.ports.get_context(constructed), Ok(0x9999));

        // 8. mach_port_destroy (3205)
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, port);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::Destroy.raw(),
                36,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert!(!process.ports.has_receive(port));
    }

    #[test]
    fn mach_vm_copy_and_read_overwrite_use_distinct_ids_and_reply_sizes() {
        let mut process = Process::new(7, 1, 10);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Task.raw()));
        let local = process.ports.construct(0x1000).unwrap();

        mem[1024..1032].copy_from_slice(b"HARMONIO");

        // mach_vm_copy (4807): 36-byte reply, copies 1024..1032 -> 2048..2056
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_quad(&mut mem, 32, 1024);
        MigEncoder::write_quad(&mut mem, 40, 8);
        MigEncoder::write_quad(&mut mem, 48, 2048);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachVmRoutine::Copy.raw(),
                56,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 4), 36);
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(&mem[2048..2056], b"HARMONIO");

        // mach_vm_read_overwrite (4808): 44-byte reply with outsize=8 at offset 36
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_quad(&mut mem, 32, 1024);
        MigEncoder::write_quad(&mut mem, 40, 8);
        MigEncoder::write_quad(&mut mem, 48, 3072);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachVmRoutine::ReadOverwrite.raw(),
                56,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 4), 44);
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u64(&mem, 36), 8);
        assert_eq!(&mem[3072..3080], b"HARMONIO");
    }

    #[test]
    fn host_page_size_kernel_version_and_legacy_mach_msg_mig_work() {
        let mut process = Process::new(9, 1, 20);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Host.raw()));
        let local = process.ports.construct(0x1000).unwrap();

        // Call _host_page_size (202) via legacy mach_msg (-31) trap!
        MigEncoder::write_header(
            &mut mem,
            0x1513,
            24,
            IdentityPort::Host.raw(),
            local,
            0,
            HostRoutine::PageSize.raw(),
        );
        let mut legacy = TrapFrame {
            number: Syscall::MachMsg as i64,
            arguments: [0, 3, 24, 128, u64::from(local), 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut legacy));
        assert_eq!(legacy.result[0], 0);
        assert_eq!(read_u32(&mem, 20), HostRoutine::PageSize.raw() + 100);
        assert_eq!(read_u64(&mem, 36), 16384);

        // host_kernel_version (201) via mach_msg2
        mem.fill(0);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Host.raw(),
                local,
                HostRoutine::KernelVersion.raw(),
                24,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        let cnt = read_u32(&mem, 40) as usize;
        assert!(std::str::from_utf8(&mem[44..44 + cnt - 1])
            .unwrap()
            .contains("Darwin Kernel Version"));
    }

    #[test]
    fn thread_set_state_and_identifier_info_round_trip() {
        let mut process = Process::new(11, 1, 777);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Thread.raw()));
        let local = process.ports.construct(0x1000).unwrap();

        // thread_set_state (3604) ARM_THREAD_STATE64
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, ThreadStateFlavor::ArmThreadState64.raw());
        MigEncoder::write_word(&mut mem, 36, 68);
        MigEncoder::write_quad(&mut mem, 40, 0x1234_5678); // x[0]
        MigEncoder::write_quad(&mut mem, 40 + 256, 0xdead_beef); // pc
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Thread.raw(),
                local,
                ThreadActRoutine::SetState.raw(),
                312,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());

        // thread_get_state (3603) verifies updated state
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, ThreadStateFlavor::ArmThreadState64.raw());
        MigEncoder::write_word(&mut mem, 36, 68);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Thread.raw(),
                local,
                ThreadActRoutine::GetState.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u64(&mem, 40), 0x1234_5678);
        assert_eq!(read_u64(&mem, 40 + 256), 0xdead_beef);

        // thread_info (3612) THREAD_IDENTIFIER_INFO (4)
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, ThreadInfoFlavor::Identifier.raw());
        MigEncoder::write_word(&mut mem, 36, 6);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Thread.raw(),
                local,
                ThreadActRoutine::Info.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u64(&mem, 40), 777);
        assert_eq!(read_u64(&mem, 48), u64::from(IdentityPort::Thread.raw()));
    }

    #[test]
    fn iokit_mig_exhaustive_routines_cover_names_paths_conformance_and_state() {
        let mut process = Process::new(15, 1, 300);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Host.raw()));
        let local = process.ports.construct(0x1000).unwrap();

        // Obtain the IOKit main/registry service port via io_registry_get_root_entry (2809) on host io_main
        let io_main = crate::darwin::ipc::io_registry_service(&process).unwrap();

        // io_registry_entry_get_name (2810) -> "product\0"
        mem.fill(0);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                io_main,
                local,
                IOKitRoutine::RegistryEntryGetName.raw(),
                24,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), IOReturn::Success.code());
        let name_len = read_u32(&mem, 40) as usize;
        assert_eq!(&mem[44..44 + name_len], b"product\0");

        // io_registry_entry_get_path (2826) -> "IODeviceTree:/product\0"
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 36, 13);
        mem[40..53].copy_from_slice(b"IODeviceTree\0");
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                io_main,
                local,
                IOKitRoutine::RegistryEntryGetPath.raw(),
                56,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), IOReturn::Success.code());
        let path_len = read_u32(&mem, 40) as usize;
        assert_eq!(&mem[44..44 + path_len], b"IODeviceTree:/product\0");

        // io_object_conforms_to (2801) -> "IOService\0" => 1
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 36, 10);
        mem[40..50].copy_from_slice(b"IOService\0");
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                io_main,
                local,
                IOKitRoutine::ObjectConformsTo.raw(),
                52,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), IOReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 1);

        // io_service_get_state (2856) -> registered | matched (0x3)
        mem.fill(0);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                io_main,
                local,
                IOKitRoutine::ServiceGetState.raw(),
                24,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), IOReturn::Success.code());
        assert_eq!(read_u64(&mem, 36), 0x3);

        // io_service_wait_quiet (2832) -> Success
        mem.fill(0);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                io_main,
                local,
                IOKitRoutine::ServiceWaitQuiet.raw(),
                32,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), IOReturn::Success.code());

        // io_device_tree_entry_exists_with_name (2887) -> exists=0
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 36, 5);
        mem[40..45].copy_from_slice(b"test\0");
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                io_main,
                local,
                IOKitRoutine::DeviceTreeEntryExistsWithName.raw(),
                48,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), IOReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 0);
    }

    #[test]
    fn port_mig_dead_name_info_ext_srights_and_kobject_work() {
        let mut process = Process::new(19, 1, 400);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Task.raw()));
        let local = process.ports.construct(0x1000).unwrap();

        // mach_port_allocate (3204) with DeadName right
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, MachPortRight::DeadName.as_u32());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::Allocate.raw(),
                36,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        let dead_port = read_u32(&mem, 36);
        assert_ne!(dead_port, 0);

        // mach_port_get_attributes (3226) with InfoExt (7) on local receive port
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, local);
        MigEncoder::write_word(&mut mem, 36, MachPortFlavor::InfoExt.raw());
        MigEncoder::write_word(&mut mem, 40, 17);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::GetAttributes.raw(),
                44,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 17);

        // mach_port_get_attributes (3226) with ServiceThrottled (9)
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, local);
        MigEncoder::write_word(&mut mem, 36, MachPortFlavor::ServiceThrottled.raw());
        MigEncoder::write_word(&mut mem, 40, 1);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::GetAttributes.raw(),
                44,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 1);

        // mach_port_get_srights (3238) on task port -> srights >= 1
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, IdentityPort::Task.raw());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::GetSrights.raw(),
                36,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert!(read_u32(&mem, 36) >= 1);

        // mach_port_kernel_object (3224) on task port -> IKOT_TASK (2)
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, IdentityPort::Task.raw());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                MachPortRoutine::KernelObject.raw(),
                36,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 2);
    }

    #[test]
    fn task_host_thread_vm_newly_implemented_flavors_and_routines() {
        let mut process = Process::new(23, 1, 500);
        let mut mem = [0u8; 4096];
        process.host_context = mem.as_mut_ptr().cast();
        process.copy_in = Some(test_read);
        process.copy_out = Some(test_write);
        assert!(process.ports.acquire_send(IdentityPort::Task.raw()));
        assert!(process.ports.acquire_send(IdentityPort::Host.raw()));
        assert!(process.ports.acquire_send(IdentityPort::Thread.raw()));
        let local = process.ports.construct(0x1000).unwrap();
        assert_eq!(
            process.ports.insert_send(local, true),
            KernReturn::Success.code()
        );

        // task_set_special_port (3410) with immutable Kernel port -> InvalidArgument
        mem.fill(0);
        MigEncoder::write_word(&mut mem, 24, 1);
        MigEncoder::write_port_descriptor(&mut mem, 28, local, PortDisposition::CopySend);
        MigEncoder::write_ndr(&mut mem, 40);
        MigEncoder::write_word(&mut mem, 48, TaskSpecialPort::Kernel.raw());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                TaskRoutine::SetSpecialPort.raw(),
                52,
                true,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::InvalidArgument.code());

        // task_set_special_port (3410) with ResourceNotify -> Success
        mem.fill(0);
        MigEncoder::write_word(&mut mem, 24, 1);
        MigEncoder::write_port_descriptor(&mut mem, 28, local, PortDisposition::CopySend);
        MigEncoder::write_ndr(&mut mem, 40);
        MigEncoder::write_word(&mut mem, 48, TaskSpecialPort::ResourceNotify.raw());
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                TaskRoutine::SetSpecialPort.raw(),
                52,
                true,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());

        // task_info (3405) with TaskInfoFlavor::Flags (25) -> 64-bit platform flags
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, TaskInfoFlavor::Flags.raw());
        MigEncoder::write_word(&mut mem, 36, 1);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Task.raw(),
                local,
                TaskRoutine::Info.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 1);

        // host_info (200) with HostInfoFlavor::ResourceSizes (10) -> 5 words
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, HostInfoFlavor::ResourceSizes.raw());
        MigEncoder::write_word(&mut mem, 36, 5);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Host.raw(),
                local,
                HostRoutine::Info.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 5);

        // host_get_atm_diagnostic_flag (223)
        mem.fill(0);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Host.raw(),
                local,
                HostRoutine::GetAtmDiagnosticFlag.raw(),
                24,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 0);

        // thread_get_state (3603) ArmExceptionState64 -> count=4
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, ThreadStateFlavor::ArmExceptionState64.raw());
        MigEncoder::write_word(&mut mem, 36, 4);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Thread.raw(),
                local,
                ThreadActRoutine::GetState.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 4);

        // thread_info (3612) SchedTimeshare -> count=5
        mem.fill(0);
        MigEncoder::write_ndr(&mut mem, 24);
        MigEncoder::write_word(&mut mem, 32, ThreadInfoFlavor::SchedTimeshare.raw());
        MigEncoder::write_word(&mut mem, 36, 5);
        assert_eq!(
            send_mig(
                &process,
                &mut mem,
                IdentityPort::Thread.raw(),
                local,
                ThreadActRoutine::Info.raw(),
                40,
                false,
            ),
            0
        );
        assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
        assert_eq!(read_u32(&mem, 36), 5);

        // mach_vm_page_query (4814) and vm_map_page_query (3817)
        for id in [MachVmRoutine::PageQuery.raw(), VmMapRoutine::PageQuery.raw()] {
            mem.fill(0);
            MigEncoder::write_ndr(&mut mem, 24);
            MigEncoder::write_quad(&mut mem, 32, 0x1000_0000);
            assert_eq!(
                send_mig(
                    &process,
                    &mut mem,
                    IdentityPort::Task.raw(),
                    local,
                    id,
                    40,
                    false,
                ),
                0
            );
            assert_eq!(read_u32(&mem, 32), KernReturn::Success.code());
            assert_eq!(read_u32(&mem, 36), 0x5);
            assert_eq!(read_u32(&mem, 40), 1);
        }
    }
}
