use crate::darwin::abi::{IdentityPort, KernReturn, MachMsgReturn};
use crate::darwin::{Process, TrapFrame};
use crate::mig::decoder::PortDisposition;
use crate::mig::encoder::MigEncoder;
use crate::mig::ids::{MachVmRoutine, MigSubsystemId};
use crate::mig::message::{MachMessage, MigReply};
use crate::mig::registry::MigSubsystem;

pub struct VmSubsystem;

impl MigSubsystem for VmSubsystem {
    fn subsystem_id(&self) -> u32 {
        MigSubsystemId::MachVm.raw()
    }

    fn can_handle(&self, id: u32) -> bool {
        MachVmRoutine::from_raw(id).is_some()
    }

    fn dispatch(
        &self,
        process: &Process,
        _frame: &TrapFrame,
        request: &MachMessage<'_>,
    ) -> Option<MigReply> {
        if request.remote != IdentityPort::Task.raw() {
            return None;
        }
        match MachVmRoutine::from_raw(request.id)? {
            MachVmRoutine::ReadOverwrite => {
                if request.size != 56 {
                    return None;
                }
                let src = request.quad(32)?;
                let size = request.quad(40)?;
                let dst = request.quad(48)?;
                let error = if size == 0 {
                    KernReturn::Success
                } else if size > 64 * 1024 * 1024 {
                    KernReturn::InvalidAddress
                } else if let (Some(read), Some(write)) = (process.copy_in, process.copy_out) {
                    let mut buf = vec![0u8; size as usize];
                    let r1 =
                        unsafe { read(process.host_context, src, buf.as_mut_ptr(), size as usize) };
                    let r2 = if r1 == 0 {
                        unsafe { write(process.host_context, dst, buf.as_ptr(), size as usize) }
                    } else {
                        KernReturn::InvalidAddress.code()
                    };
                    if r1 == 0 && r2 == 0 {
                        KernReturn::Success
                    } else {
                        KernReturn::InvalidAddress
                    }
                } else {
                    KernReturn::InvalidAddress
                };
                Some(MigReply::kern_return(error))
            }
            MachVmRoutine::Map => {
                if request.size != 100
                    || !request.is_complex()
                    || request.word(24)? != 1
                    || request.word(28)? != 0
                {
                    return None;
                }
                let Some(map) = process.vm_map else {
                    return Some(MigReply::msg_status(MachMsgReturn::SendInvalidDest));
                };
                let mut address = request.quad(48)?;
                let size = request.quad(56)?;
                let mask = request.quad(64)?;
                let flags = request.word(72)?;
                let current_protection = request.word(88)?;
                let maximum_protection = request.word(92)?;
                if current_protection & !maximum_protection != 0 {
                    return None;
                }
                let error = unsafe {
                    map(
                        process.host_context,
                        &mut address,
                        size,
                        mask,
                        flags,
                        current_protection,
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
            MachVmRoutine::Remap => {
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
            MachVmRoutine::Reallocate => {
                if request.size != 80 || request.is_complex() || !request.has_ndr_at(24) {
                    return None;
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
    }
}
