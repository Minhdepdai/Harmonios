//! BSD file metadata calls resolve through the same guest-owned descriptor
//! table as open/close. Paths are composed from registered virtual paths and
//! the native layer confines their canonical targets to the extracted sysroot.
use super::{Process, TrapFrame};

const STAT64_SIZE: usize = 144;
const MAX_PATH: usize = 1024;
const AT_FDCWD: i32 = -2;
const EFAULT: u32 = 14;
const EINVAL: u32 = 22;
const ENOENT: u32 = 2;
const EBADF: u32 = 9;
const ENAMETOOLONG: u32 = 63;

fn read_path(process: &Process, address: u64, path: &mut [u8; MAX_PATH]) -> Result<usize, u32> {
    let read = process.copy_in.ok_or(EFAULT)?;
    for index in 0..MAX_PATH {
        if unsafe {
            read(
                process.host_context,
                address.wrapping_add(index as u64),
                path.as_mut_ptr().add(index),
                1,
            )
        } != 0
        {
            return Err(EFAULT);
        }
        if path[index] == 0 {
            return if index == 0 { Err(ENOENT) } else { Ok(index) };
        }
    }
    Err(ENAMETOOLONG)
}

fn rooted_relative_path(
    process: &Process,
    descriptor: u32,
    path: &[u8],
) -> Result<([u8; MAX_PATH], usize), u32> {
    let mut parent = [0u8; MAX_PATH];
    let parent_size = process.files.path(descriptor, &mut parent).ok_or(EBADF)?;
    let mut slash = parent_size - 1;
    if slash == 0 || parent[slash - 1] != b'/' {
        parent[slash] = b'/';
        slash += 1;
    }
    let size = slash
        .checked_add(path.len())
        .filter(|size| *size < MAX_PATH)
        .ok_or(ENAMETOOLONG)?;
    parent[slash..size].copy_from_slice(path);
    Ok((parent, size))
}

fn fstatat_path(
    process: &Process,
    descriptor: i32,
    path: &[u8],
) -> Result<([u8; MAX_PATH], usize), u32> {
    if path.first() == Some(&b'/') {
        let mut rooted = [0u8; MAX_PATH];
        rooted[..path.len()].copy_from_slice(path);
        return Ok((rooted, path.len()));
    }
    if descriptor == AT_FDCWD {
        if super::vpm_proc::is_simulator_mode() {
            let cwd = super::vpm_proc::cwd_of(process.pid);
            let base = cwd.trim_end_matches('/');
            let size = base
                .len()
                .checked_add(1 + path.len())
                .filter(|size| *size < MAX_PATH)
                .ok_or(ENAMETOOLONG)?;
            let mut rooted = [0u8; MAX_PATH];
            rooted[..base.len()].copy_from_slice(base.as_bytes());
            rooted[base.len()] = b'/';
            rooted[base.len() + 1..size].copy_from_slice(path);
            return Ok((rooted, size));
        }
        let size = path
            .len()
            .checked_add(1)
            .filter(|size| *size < MAX_PATH)
            .ok_or(ENAMETOOLONG)?;
        let mut rooted = [0u8; MAX_PATH];
        rooted[0] = b'/';
        rooted[1..size].copy_from_slice(path);
        return Ok((rooted, size));
    }
    if descriptor < 0 {
        return Err(EBADF);
    }
    rooted_relative_path(process, descriptor as u32, path)
}

pub(super) fn stat(process: &Process, frame: &TrapFrame, number: i32) -> Option<u32> {
    let callback = process.file_stat?;
    let copy_out = process.copy_out?;
    let (parent, path, flags, output) = match number {
        // Confined native lookup rejects symlinks; in full simulator mode,
        // lstat* variants pass flags=1 (AT_SYMLINK_NOFOLLOW) to the chroot VFS.
        188 | 190 | 279 | 280 | 338 | 340 | 341 | 342 => {
            let mut path = [0u8; MAX_PATH];
            let mut size = match read_path(process, frame.arguments[0], &mut path) {
                Ok(size) => size,
                Err(error) => return Some(error),
            };
            if super::vpm_proc::is_simulator_mode() && path[0] != b'/' {
                match fstatat_path(process, AT_FDCWD, &path[..size]) {
                    Ok((resolved, rsize)) => {
                        path = resolved;
                        size = rsize;
                    }
                    Err(error) => return Some(error),
                }
            }
            let stat_flags = if super::vpm_proc::is_simulator_mode()
                && matches!(number, 190 | 280 | 340 | 342)
            {
                1
            } else {
                0
            };
            (-1, Some((path, size)), stat_flags, frame.arguments[1])
        }
        189 | 281 | 339 | 343 => {
            let guest = match u32::try_from(frame.arguments[0]) {
                Ok(guest) => guest,
                Err(_) => return Some(EBADF),
            };
            let parent = match process.files.host(guest) {
                Some(parent) => parent,
                None => return Some(EBADF),
            };
            (parent, None, 0, frame.arguments[1])
        }
        469 | 470 => {
            let flags = frame.arguments[3];
            // The data backend already opens every path component with
            // O_NOFOLLOW. Both Darwin no-follow variants are satisfied for
            // the regular files and directories exposed by that mount.
            let sim_mode = super::vpm_proc::is_simulator_mode();
            let supported = if process.file_mutate.is_some() || sim_mode {
                0x820
            } else {
                0
            };
            if flags & !supported != 0 {
                return Some(EINVAL);
            }
            let mut path = [0u8; MAX_PATH];
            let size = match read_path(process, frame.arguments[1], &mut path) {
                Ok(size) => size,
                Err(error) => return Some(error),
            };
            let stat_flags = if sim_mode && (flags & 0x820) != 0 { 1 } else { 0 };
            match fstatat_path(process, frame.arguments[0] as i32, &path[..size]) {
                Ok((path, size)) => (-1, Some((path, size)), stat_flags, frame.arguments[2]),
                Err(error) => return Some(error),
            }
        }
        _ => return None,
    };
    let mut bytes = [0u8; STAT64_SIZE];
    if let Some((ref p, size)) = path {
        if super::pty::stat_tty_path(process, &p[..size], &mut bytes) {
            let error =
                unsafe { copy_out(process.host_context, output, bytes.as_ptr(), bytes.len()) };
            return Some(if error == 0 { 0 } else { EFAULT });
        }
    } else if matches!(number, 189 | 281 | 339 | 343) {
        if let Ok(guest) = u32::try_from(frame.arguments[0]) {
            if super::pty::stat_tty_fd(process, guest, &mut bytes) {
                let error =
                    unsafe { copy_out(process.host_context, output, bytes.as_ptr(), bytes.len()) };
                return Some(if error == 0 { 0 } else { EFAULT });
            }
        }
    }
    let (path_pointer, path_length) = path
        .as_ref()
        .map_or((std::ptr::null(), 0), |(path, size)| (path.as_ptr(), *size));
    let error = unsafe {
        callback(
            process.host_context,
            parent,
            path_pointer,
            path_length,
            flags,
            bytes.as_mut_ptr(),
            bytes.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    let error = unsafe { copy_out(process.host_context, output, bytes.as_ptr(), bytes.len()) };
    if error != 0 {
        return Some(EFAULT);
    }
    if matches!(number, 279 | 280 | 281 | 341 | 342 | 343) && frame.arguments[3] != 0 {
        // Extended stat variants take (..., void *xsecurity, size_t *xsecurity_size).
        // Report 0 bytes of ACL/security metadata so copyfile() proceeds cleanly.
        let zero = 0u64.to_le_bytes();
        let sec_err =
            unsafe { copy_out(process.host_context, frame.arguments[3], zero.as_ptr(), zero.len()) };
        if sec_err != 0 {
            return Some(EFAULT);
        }
    }
    Some(0)
}

pub(super) fn access(process: &Process, frame: &TrapFrame, number: i32) -> Option<u32> {
    let callback = process.file_stat?;
    let (address, mode) = match number {
        33 => (frame.arguments[0], frame.arguments[1]),
        466 => {
            // Darwin AT_EACCESS | AT_SYMLINK_NOFOLLOW. The confined mount
            // already checks host effective credentials and rejects symlinks.
            if frame.arguments[3] & !0x30 != 0 {
                return Some(EINVAL);
            }
            (frame.arguments[1], frame.arguments[2])
        }
        _ => return None,
    };
    if mode & !7 != 0 {
        return Some(EINVAL);
    }
    let mut path = [0u8; MAX_PATH];
    let size = match read_path(process, address, &mut path) {
        Ok(size) => size,
        Err(error) => return Some(error),
    };
    let (path, size) = if number == 466 {
        match fstatat_path(process, frame.arguments[0] as i32, &path[..size]) {
            Ok(resolved) => resolved,
            Err(error) => return Some(error),
        }
    } else {
        (path, size)
    };
    if super::pty::is_ptmx_path(&path[..size]) || super::pty::is_slave_tty_path(&path[..size]) {
        return Some(0);
    }
    let mut metadata = [0u8; STAT64_SIZE];
    let access_stat_flags = if number == 466
        && super::vpm_proc::is_simulator_mode()
        && (frame.arguments[3] & 0x20) != 0
    {
        1
    } else {
        0
    };
    let error = unsafe {
        callback(
            process.host_context,
            -1,
            path.as_ptr(),
            size,
            access_stat_flags,
            metadata.as_mut_ptr(),
            metadata.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    if mode & 2 != 0 {
        let Some(mutate) = process.file_mutate else {
            return Some(13);
        };
        let error = unsafe {
            mutate(
                process.host_context,
                33,
                path.as_ptr(),
                size,
                std::ptr::null(),
                0,
                0,
            )
        };
        if error != 0 {
            return Some(error);
        }
    }
    let permissions = u16::from_le_bytes(metadata[4..6].try_into().unwrap());
    if mode & 1 != 0 && permissions & 0o111 == 0 {
        return Some(13);
    }
    Some(0)
}

pub(super) fn getattrlist(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let stat = process.file_stat?;
    let copy_in = process.copy_in?;
    let copy_out = process.copy_out?;
    let [address, attributes, output, capacity, flags, ..] = frame.arguments;
    let mut path = [0; MAX_PATH];
    let size = match read_path(process, address, &mut path) {
        Ok(size) => size,
        Err(error) => return Some(error),
    };
    let in_data_home = [
        crate::bootstrap::GUEST_DATA_HOME.as_bytes(),
        b"/var/mobile",
        b"/private/var/mobile",
        b"/var/jb",
        b"/private/var/jb",
    ]
    .iter()
    .any(|prefix| {
        path[..size]
            .strip_prefix(*prefix)
            .is_some_and(|relative| relative.is_empty() || relative[0] == b'/')
    });
    let mut list = [0u8; 24];
    if unsafe {
        copy_in(
            process.host_context,
            attributes,
            list.as_mut_ptr(),
            list.len(),
        )
    } != 0
    {
        return Some(EFAULT);
    }
    if u16::from_le_bytes(list[..2].try_into().unwrap()) != 5 || capacity < 4 {
        return Some(EINVAL);
    }
    let mut metadata = [0; STAT64_SIZE];
    let getattr_stat_flags = if super::vpm_proc::is_simulator_mode() && (flags & 1) != 0 {
        1
    } else {
        0
    };
    let error = unsafe {
        stat(
            process.host_context,
            -1,
            path.as_ptr(),
            size,
            getattr_stat_flags,
            metadata.as_mut_ptr(),
            metadata.len(),
        )
    };
    if error != 0 {
        return Some(error);
    }
    const RETURNED_ATTRS: u32 = 0x8000_0000;
    const NAME: u32 = 0x0000_0001;
    const DEVID: u32 = 0x0000_0002;
    const FSID: u32 = 0x0000_0004;
    const OBJECT_TYPE: u32 = 0x0000_0008;
    const OBJTAG: u32 = 0x0000_0010;
    const OBJID: u32 = 0x0000_0020;
    const PAROBJID: u32 = 0x0000_0080;
    const CRTIME: u32 = 0x0000_0200;
    const MODTIME: u32 = 0x0000_0400;
    const CHGTIME: u32 = 0x0000_0800;
    const ACCTIME: u32 = 0x0000_1000;
    const OWNER: u32 = 0x0000_8000;
    const GROUP: u32 = 0x0001_0000;
    const ACCESS_MASK: u32 = 0x0002_0000;
    const FILE_FLAGS: u32 = 0x0004_0000;
    const FILE_ID: u32 = 0x0200_0000;
    const PARENT_ID: u32 = 0x0400_0000;
    const FULL_PATH: u32 = 0x0800_0000;
    const ADDEDTIME: u32 = 0x1000_0000;
    const DATA_PROTECT_FLAGS: u32 = 0x4000_0000;
    const LINK_COUNT: u32 = 0x0000_0001;
    const FILE_TOTALSIZE: u32 = 0x0000_0002;
    const FILE_ALLOCSIZE: u32 = 0x0000_0004;
    const FILE_DATALENGTH: u32 = 0x0000_0200;
    const FILE_DATAALLOCSIZE: u32 = 0x0000_0400;
    const SUPPORTED: u32 = RETURNED_ATTRS
        | NAME
        | FSID
        | OBJECT_TYPE
        | CRTIME
        | MODTIME
        | CHGTIME
        | ACCTIME
        | OWNER
        | GROUP
        | ACCESS_MASK
        | FILE_FLAGS
        | FILE_ID
        | FULL_PATH
        | ADDEDTIME
        | DATA_PROTECT_FLAGS;
    const SUPPORTED_FILES: u32 =
        LINK_COUNT | FILE_TOTALSIZE | FILE_ALLOCSIZE | FILE_DATALENGTH | FILE_DATAALLOCSIZE;
    let requested = u32::from_le_bytes(list[4..8].try_into().unwrap());
    let vol_req = u32::from_le_bytes(list[8..12].try_into().unwrap());
    let dir_req = u32::from_le_bytes(list[12..16].try_into().unwrap());
    let files = u32::from_le_bytes(list[16..20].try_into().unwrap());
    let fork_req = u32::from_le_bytes(list[20..24].try_into().unwrap());
    let mode = u16::from_le_bytes(metadata[4..6].try_into().unwrap()) as u32;
    let file_type: u32 = match mode & 0o170000 {
        0o100000 => 1,
        0o040000 => 2,
        0o120000 => 5,
        _ => 0,
    };
    let returned = requested & SUPPORTED;
    let returned_files = if file_type == 2 {
        0
    } else {
        files & SUPPORTED_FILES
    };
    let foundation_path_query = flags == 0x2001
        && requested == (FULL_PATH | ACCESS_MASK | OBJECT_TYPE)
        && files == LINK_COUNT;
    let cfurl_resource_query = (flags & !0x827 == 0)
        && vol_req == 0
        && (returned & RETURNED_ATTRS != 0);
    // Simulator Mode volume UUID / volume attributes queries (e.g. `fseventsd` querying
    // `ATTR_VOL_UUID = 0x40000`, `securityd`/`bluetoothd` querying `ATTR_VOL_INFO|ATTR_VOL_ATTRIBUTES = 0xc0000000`).
    if super::vpm_proc::is_simulator_mode()
        && vol_req != 0
        && (vol_req & !(0x8000_0000 | 0x4000_0000 | 0x0004_0000)) == 0
        && (vol_req & (0x4000_0000 | 0x0004_0000)) != 0
        && (requested & !RETURNED_ATTRS) == 0
        && dir_req == 0
        && files == 0
        && fork_req == 0
    {
        const VOL_UUID: [u8; 16] = [
            0x2e, 0x2a, 0xb4, 0x7b, 0x9c, 0x29, 0x3d, 0x5b,
            0x9f, 0x11, 0x2f, 0x6e, 0x6c, 0x2c, 0x1a, 0x27,
        ];
        let mut vbuf = [0u8; 96];
        let mut vused = 4usize;
        if requested & RETURNED_ATTRS != 0 {
            vbuf[4..8].copy_from_slice(&RETURNED_ATTRS.to_le_bytes());
            vbuf[8..12].copy_from_slice(&(vol_req & (0x4000_0000 | 0x0004_0000)).to_le_bytes());
            vused += 20;
        }
        if vol_req & 0x0004_0000 != 0 {
            vbuf[vused..vused + 16].copy_from_slice(&VOL_UUID);
            vused += 16;
        }
        if vol_req & 0x4000_0000 != 0 {
            // `vol_attributes_attr_t`: two `attribute_set_t` (validattr[20] + nativeattr[20]).
            for off in [0usize, 20usize] {
                vbuf[vused + off..vused + off + 4].copy_from_slice(&SUPPORTED.to_le_bytes());
                vbuf[vused + off + 4..vused + off + 8]
                    .copy_from_slice(&(0x8000_0000u32 | 0x4000_0000 | 0x0004_0000).to_le_bytes());
                vbuf[vused + off + 8..vused + off + 12].copy_from_slice(&1u32.to_le_bytes());
                vbuf[vused + off + 12..vused + off + 16]
                    .copy_from_slice(&SUPPORTED_FILES.to_le_bytes());
            }
            vused += 40;
        }
        if capacity < vused as u64 && flags & 4 == 0 {
            return Some(34);
        }
        vbuf[..4].copy_from_slice(&(vused as u32).to_le_bytes());
        return Some(
            if unsafe {
                copy_out(
                    process.host_context,
                    output,
                    vbuf.as_ptr(),
                    vused.min(capacity as usize),
                )
            } == 0
            {
                0
            } else {
                EFAULT
            },
        );
    }
    const DIR_LINKCOUNT: u32 = 0x0000_0001;
    let returned_dir = if file_type == 2 {
        dir_req & DIR_LINKCOUNT
    } else {
        0
    };
    // When returned attributes are requested, unsupported attributes can be
    // omitted provided the caller did not ask for their packed placeholders
    // (FSOPT_PACK_INVAL_ATTRS = 0x8). Volume queries keep ENOTSUP.
    if ((flags & !0x827 != 0) && !foundation_path_query && !cfurl_resource_query)
        || (vol_req != 0)
        || (returned & RETURNED_ATTRS == 0
            && (requested != returned
                || files != returned_files
                || dir_req != returned_dir
                || fork_req != 0))
    {
        static LOGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        // 0x2b (NAME | DEVID | OBJTYPE | OBJID) is Darwin libc realpath()'s fast-path
        // probe, which intentionally receives ENOTSUP (45) to fall back to lstat/readlink.
        if requested != 0x2b && LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 16 {
            super::xpc::console_line(
                process,
                format_args!(
                    "getattrlist ENOTSUP flags=0x{flags:x} cmn=0x{requested:x} vol=0x{vol_req:x} dir=0x{dir_req:x} file=0x{files:x} fork=0x{fork_req:x} path={}",
                    String::from_utf8_lossy(&path[..size])
                ),
            );
        }
        return Some(45);
    }
    let mut bytes = [0u8; MAX_PATH * 2 + 256];
    let mut used = 4;
    if returned & RETURNED_ATTRS != 0 {
        bytes[used..used + 4].copy_from_slice(&returned.to_le_bytes());
        bytes[used + 8..used + 12].copy_from_slice(&returned_dir.to_le_bytes());
        bytes[used + 12..used + 16].copy_from_slice(&returned_files.to_le_bytes());
        used += 20;
    }
    let name_reference = used;
    if returned & NAME != 0 {
        used += 8;
    }
    if returned & DEVID != 0 {
        bytes[used..used + 4].copy_from_slice(&metadata[0..4]);
        used += 4;
    }
    if returned & FSID != 0 {
        bytes[used..used + 4].copy_from_slice(&metadata[0..4]);
        bytes[used + 4..used + 8].copy_from_slice(&0u32.to_le_bytes());
        used += 8;
    }
    if returned & OBJECT_TYPE != 0 {
        bytes[used..used + 4].copy_from_slice(&file_type.to_le_bytes());
        used += 4;
    }
    if returned & OBJTAG != 0 {
        bytes[used..used + 4].copy_from_slice(&26u32.to_le_bytes()); // VT_APFS
        used += 4;
    }
    if returned & OBJID != 0 {
        bytes[used..used + 8].copy_from_slice(&metadata[8..16]);
        used += 8;
    }
    if returned & PAROBJID != 0 {
        let parent_ino: u64 = if &path[..size] == b"/" || &path[..size] == b"/private/var" {
            1
        } else {
            2
        };
        bytes[used..used + 8].copy_from_slice(&parent_ino.to_le_bytes());
        used += 8;
    }
    if returned & CRTIME != 0 {
        bytes[used..used + 16].copy_from_slice(&metadata[80..96]);
        used += 16;
    }
    if returned & MODTIME != 0 {
        bytes[used..used + 16].copy_from_slice(&metadata[48..64]);
        used += 16;
    }
    if returned & CHGTIME != 0 {
        bytes[used..used + 16].copy_from_slice(&metadata[64..80]);
        used += 16;
    }
    if returned & ACCTIME != 0 {
        bytes[used..used + 16].copy_from_slice(&metadata[32..48]);
        used += 16;
    }
    let owner = if in_data_home { 2000 } else { 0 };
    for (attribute, value) in [
        (OWNER, owner),
        (GROUP, owner),
        (ACCESS_MASK, mode & 0o7777),
        (FILE_FLAGS, 0),
    ] {
        if returned & attribute != 0 {
            bytes[used..used + 4].copy_from_slice(&value.to_le_bytes());
            used += 4;
        }
    }
    if returned & FILE_ID != 0 {
        bytes[used..used + 8].copy_from_slice(&metadata[8..16]);
        used += 8;
    }
    if returned & PARENT_ID != 0 {
        let parent_ino: u64 = if &path[..size] == b"/" || &path[..size] == b"/private/var" {
            1
        } else {
            2
        };
        bytes[used..used + 8].copy_from_slice(&parent_ino.to_le_bytes());
        used += 8;
    }
    let path_reference = used;
    if returned & FULL_PATH != 0 {
        used += 8;
    }
    if returned & ADDEDTIME != 0 {
        bytes[used..used + 16].copy_from_slice(&metadata[64..80]);
        used += 16;
    }
    if returned & DATA_PROTECT_FLAGS != 0 {
        // Class D (PROTECTION_CLASS_D = 4, readable while locked / no per-file encryption),
        // required by keybagd, timed, Foundation, and PosterBoard.
        bytes[used..used + 4].copy_from_slice(&4u32.to_le_bytes());
        used += 4;
    }
    if returned_dir & DIR_LINKCOUNT != 0 {
        let links = (u16::from_le_bytes(metadata[6..8].try_into().unwrap()) as u32).max(2);
        bytes[used..used + 4].copy_from_slice(&links.to_le_bytes());
        used += 4;
    }
    if returned_files & LINK_COUNT != 0 {
        let links = u16::from_le_bytes(metadata[6..8].try_into().unwrap()) as u32;
        bytes[used..used + 4].copy_from_slice(&links.to_le_bytes());
        used += 4;
    }
    let file_size = u64::from_le_bytes(metadata[96..104].try_into().unwrap());
    let alloc_size = u64::from_le_bytes(metadata[104..112].try_into().unwrap()).saturating_mul(512);
    if returned_files & FILE_TOTALSIZE != 0 {
        bytes[used..used + 8].copy_from_slice(&file_size.to_le_bytes());
        used += 8;
    }
    if returned_files & FILE_ALLOCSIZE != 0 {
        bytes[used..used + 8].copy_from_slice(&alloc_size.to_le_bytes());
        used += 8;
    }
    if returned_files & FILE_DATALENGTH != 0 {
        bytes[used..used + 8].copy_from_slice(&file_size.to_le_bytes());
        used += 8;
    }
    if returned_files & FILE_DATAALLOCSIZE != 0 {
        bytes[used..used + 8].copy_from_slice(&alloc_size.to_le_bytes());
        used += 8;
    }
    if returned & NAME != 0 {
        let trimmed = &path[..size];
        let trimmed = match trimmed.iter().rposition(|&b| b != b'/') {
            Some(last) => &trimmed[..=last],
            None => b"/",
        };
        let leaf = match trimmed.iter().rposition(|&b| b == b'/') {
            Some(slash) if slash + 1 < trimmed.len() => &trimmed[slash + 1..],
            _ => trimmed,
        };
        bytes[name_reference..name_reference + 4]
            .copy_from_slice(&((used - name_reference) as u32).to_le_bytes());
        bytes[name_reference + 4..name_reference + 8]
            .copy_from_slice(&((leaf.len() + 1) as u32).to_le_bytes());
        bytes[used..used + leaf.len()].copy_from_slice(leaf);
        used += (leaf.len() + 4) & !3;
    }
    if returned & FULL_PATH != 0 {
        bytes[path_reference..path_reference + 4]
            .copy_from_slice(&((used - path_reference) as u32).to_le_bytes());
        bytes[path_reference + 4..path_reference + 8]
            .copy_from_slice(&((size + 1) as u32).to_le_bytes());
        bytes[used..used + size].copy_from_slice(&path[..size]);
        used += (size + 4) & !3;
    }
    if capacity < used as u64 && flags & 4 == 0 {
        return Some(34);
    }
    bytes[..4].copy_from_slice(&(used as u32).to_le_bytes());
    Some(
        if unsafe {
            copy_out(
                process.host_context,
                output,
                bytes.as_ptr(),
                used.min(capacity as usize),
            )
        } == 0
        {
            0
        } else {
            EFAULT
        },
    )
}

pub(super) fn directory(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let callback = process.read_directory?;
    let copy_out = process.copy_out?;
    let guest = match u32::try_from(frame.arguments[0]) {
        Ok(guest) => guest,
        Err(_) => return Some(Err(EBADF)),
    };
    let Some(host) = process.files.host(guest) else {
        return Some(Err(EBADF));
    };
    let capacity = frame.arguments[2];
    if capacity > i64::MAX as u64 {
        return Some(Err(EINVAL));
    }
    if frame.arguments[1] == 0
        || frame.arguments[3] == 0
        || frame.arguments[1].checked_add(capacity).is_none()
    {
        return Some(Err(EFAULT));
    }
    let extended = capacity >= 1024; // XNU dirent_private.h
    let usable = capacity.saturating_sub(if extended { 4 } else { 0 });
    // The native trap router may run on a small platform-owned signal stack.
    // The directory backend also needs scratch space; do not nest two 4 KiB
    // stack buffers under the Rust IPC/dispatch frames.
    let mut bytes = vec![0u8; 4096];
    let size = usable.min(bytes.len() as u64) as usize;
    let mut count = 0usize;
    let mut position = 0i64;
    let error = unsafe {
        callback(
            process.host_context,
            host,
            bytes.as_mut_ptr(),
            size,
            &mut count,
            &mut position,
        )
    };
    if error != 0 {
        return Some(Err(error));
    }
    if count > size {
        return Some(Err(5));
    }
    // Inject synthetic mount-point directory entries in standalone per-app mode
    // so file managers browsing `/` or `/var` can navigate into `/var` and `/var/mobile`.
    // In full simulator mode, `ios-root/` already contains real `/var` and `/private/var/mobile`.
    let mut vpath_buf = [0u8; 1024];
    if !super::vpm_proc::is_simulator_mode() {
        if let Some(vlen) = process.files.path(guest, &mut vpath_buf) {
            let mut vpath = &vpath_buf[..vlen];
            while vpath.last() == Some(&0) {
                vpath = &vpath[..vpath.len() - 1];
            }
            while vpath.len() > 1 && vpath.ends_with(b"/") {
                vpath = &vpath[..vpath.len() - 1];
            }
            let synthetic: Option<(&[u8], u64)> = match vpath {
                b"/" | b"/." => Some((b"var", 0x7661_7200)),
                b"/var" | b"/private/var" => Some((b"mobile", 0x6d6f_6200)),
                _ => None,
            };
            if let Some((name, ino)) = synthetic {
                let mut present = false;
                let mut at = 0usize;
                while at + 21 <= count {
                    let reclen = u16::from_le_bytes([bytes[at + 16], bytes[at + 17]]) as usize;
                    let namlen = u16::from_le_bytes([bytes[at + 18], bytes[at + 19]]) as usize;
                    if reclen < 21 || at + reclen > count {
                        break;
                    }
                    if at + 21 + namlen <= count && &bytes[at + 21..at + 21 + namlen] == name {
                        present = true;
                        break;
                    }
                    at += reclen;
                }
                let rec_len = (25 + name.len() + 7) & !7;
                if !present
                    && count + rec_len <= size
                    && process.files.mark_synthetic_dir_emitted(guest)
                {
                    let entry = &mut bytes[count..count + rec_len];
                    entry.fill(0);
                    entry[0..8].copy_from_slice(&ino.to_le_bytes());
                    entry[8..16].copy_from_slice(&0x7fff_fff0i64.to_le_bytes());
                    entry[16..18].copy_from_slice(&(rec_len as u16).to_le_bytes());
                    entry[18..20].copy_from_slice(&(name.len() as u16).to_le_bytes());
                    entry[20] = 4; // DT_DIR
                    entry[21..21 + name.len()].copy_from_slice(name);
                    count += rec_len;
                }
            }
        }
    }
    if count != 0
        && unsafe {
            copy_out(
                process.host_context,
                frame.arguments[1],
                bytes.as_ptr(),
                count,
            )
        } != 0
    {
        return Some(Err(EFAULT));
    }
    if unsafe {
        copy_out(
            process.host_context,
            frame.arguments[3],
            position.to_le_bytes().as_ptr(),
            8,
        )
    } != 0
    {
        return Some(Err(EFAULT));
    }
    if extended {
        let flags = u32::from(count == 0).to_le_bytes();
        if unsafe {
            copy_out(
                process.host_context,
                frame.arguments[1] + capacity - 4,
                flags.as_ptr(),
                4,
            )
        } != 0
        {
            return Some(Err(EFAULT));
        }
    }
    Some(Ok(count as u64))
}

// Partial reads are legal BSD results. Bound trap-stack use without allocating
// or touching host descriptor numbers supplied directly by a guest.
pub(super) fn read(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let callback = process.file_read?;
    let copy_out = process.copy_out?;
    let guest = match u32::try_from(frame.arguments[0]) {
        Ok(guest) => guest,
        Err(_) => return Some(Err(EBADF)),
    };
    let Some(host) = process.files.host(guest) else {
        return Some(Err(EBADF));
    };
    let length = frame.arguments[2];
    if length > i64::MAX as u64 {
        return Some(Err(EINVAL));
    }
    if length != 0 && frame.arguments[1] == 0 {
        return Some(Err(EFAULT));
    }
    let offset = if matches!(frame.number as i32, 153 | 414) {
        if frame.arguments[3] > i64::MAX as u64 {
            return Some(Err(EINVAL));
        }
        frame.arguments[3] as i64
    } else {
        -1
    };
    // A large asset catalog would otherwise need one host round trip per
    // 4 KiB window: the UIKit back-button glyph is drawn from a 3.3 MiB
    // Assets.car and the SF Symbols catalog is 108 MiB, so the window turned
    // one glyph lookup into thousands of traps. When the host can write into
    // guest memory directly the read lands in the guest buffer with no
    // window and no second copy.
    if let Some(read_into) = process.file_read_into {
        let size = length.min(1u64 << 30) as usize;
        let mut count = 0usize;
        let error = unsafe {
            read_into(
                process.host_context,
                host,
                frame.arguments[1],
                size,
                offset,
                &mut count,
            )
        };
        if error != 0 {
            if error != EFAULT {
                return Some(Err(error));
            }
            // The guest buffer is not writable as one block. Fall back to
            // the bounded copy so the read still serves the leading bytes.
        } else {
            if count > size {
                return Some(Err(5));
            }
            return Some(Ok(count as u64));
        }
    }
    let mut bytes = [0u8; 4096];
    let size = length.min(bytes.len() as u64) as usize;
    let mut count = 0usize;
    let error = unsafe {
        callback(
            process.host_context,
            host,
            bytes.as_mut_ptr(),
            size,
            offset,
            &mut count,
        )
    };
    if error != 0 {
        return Some(Err(error));
    }
    if count > size {
        return Some(Err(5));
    }
    if count != 0
        && unsafe {
            copy_out(
                process.host_context,
                frame.arguments[1],
                bytes.as_ptr(),
                count,
            )
        } != 0
    {
        return Some(Err(EFAULT));
    }
    Some(Ok(count as u64))
}

pub(super) fn write(
    process: &Process,
    frame: &TrapFrame,
    positioned: bool,
) -> Option<Result<u64, u32>> {
    let callback = process.file_write?;
    let copy_in = process.copy_in?;
    Some((|| {
        let guest = u32::try_from(frame.arguments[0]).map_err(|_| EBADF)?;
        let file = process
            .files
            .lease(guest, process.host_context, process.close)
            .ok_or(EBADF)?;
        if file.kind() != crate::vfs::DescriptorKind::File {
            return Err(EBADF);
        }
        let length = i64::try_from(frame.arguments[2]).map_err(|_| EINVAL)?;
        let offset = if positioned {
            i64::try_from(frame.arguments[3]).map_err(|_| EINVAL)?
        } else {
            -1
        };
        if length < 0 {
            return Err(EINVAL);
        }
        let total = length as usize;
        if total == 0 {
            let empty = [0u8; 0];
            let mut count = 0usize;
            let error = unsafe {
                callback(
                    process.host_context,
                    file.host(),
                    empty.as_ptr(),
                    0,
                    offset,
                    &mut count,
                )
            };
            if error != 0 {
                return Err(error);
            }
            return Ok(0);
        }
        let chunk_cap = total.min(16384);
        let mut bytes = vec![0u8; chunk_cap];
        let mut total_written = 0usize;
        while total_written < total {
            let chunk_len = (total - total_written).min(chunk_cap);
            let src_addr = frame.arguments[1]
                .checked_add(total_written as u64)
                .ok_or(EFAULT)?;
            if unsafe {
                copy_in(
                    process.host_context,
                    src_addr,
                    bytes.as_mut_ptr(),
                    chunk_len,
                )
            } != 0
            {
                return if total_written > 0 {
                    Ok(total_written as u64)
                } else {
                    Err(EFAULT)
                };
            }
            let chunk_offset = if positioned {
                offset
                    .checked_add(total_written as i64)
                    .ok_or(EINVAL)?
            } else {
                -1
            };
            let mut count = 0usize;
            let error = unsafe {
                callback(
                    process.host_context,
                    file.host(),
                    bytes.as_ptr(),
                    chunk_len,
                    chunk_offset,
                    &mut count,
                )
            };
            if error != 0 {
                return if total_written > 0 {
                    Ok(total_written as u64)
                } else {
                    Err(error)
                };
            }
            if count > chunk_len {
                return Err(5);
            }
            total_written += count;
            if count < chunk_len {
                break;
            }
        }
        Ok(total_written as u64)
    })())
}

pub(super) fn mutate(process: &Process, frame: &TrapFrame, number: i32) -> Option<u32> {
    let callback = process.file_mutate?;
    let args = frame.arguments;
    let (operation, from_fd, from_address, to, raw_to, argument) = match number {
        9 => (9, AT_FDCWD, args[1], Some((AT_FDCWD, args[0])), false, 0),
        10 | 137 => (
            10,
            AT_FDCWD,
            args[0],
            None,
            false,
            if number == 137 { 0x80 } else { 0 },
        ),
        57 => (57, AT_FDCWD, args[1], Some((AT_FDCWD, args[0])), true, 0),
        128 => (128, AT_FDCWD, args[0], Some((AT_FDCWD, args[1])), false, 0),
        136 => (136, AT_FDCWD, args[0], None, false, args[1] as u32),
        465 => (
            128,
            args[0] as i32,
            args[1],
            Some((args[2] as i32, args[3])),
            false,
            0,
        ),
        471 => (
            9,
            args[2] as i32,
            args[3],
            Some((args[0] as i32, args[1])),
            false,
            args[4] as u32,
        ),
        472 => (10, args[0] as i32, args[1], None, false, args[2] as u32),
        474 => (
            57,
            args[1] as i32,
            args[2],
            Some((AT_FDCWD, args[0])),
            true,
            0,
        ),
        475 => (136, args[0] as i32, args[1], None, false, args[2] as u32),
        487 if (args[2] & !0x1f) == 0 => (
            128,
            AT_FDCWD,
            args[0],
            Some((AT_FDCWD, args[1])),
            false,
            (args[2] as u32) & 0x7,
        ),
        488 if (args[4] & !0x1f) == 0 => (
            128,
            args[0] as i32,
            args[1],
            Some((args[2] as i32, args[3])),
            false,
            (args[4] as u32) & 0x7,
        ),
        _ => return None,
    };
    let resolve = |fd, address| {
        let mut path = [0; MAX_PATH];
        let size = read_path(process, address, &mut path)?;
        fstatat_path(process, fd, &path[..size])
    };
    let result = (|| {
        let (from, from_size) = resolve(from_fd, from_address)?;
        let (to_path, to_size) = match to {
            Some((fd, address)) if !raw_to => resolve(fd, address)?,
            Some((_, address)) => {
                let mut path = [0; MAX_PATH];
                let size = read_path(process, address, &mut path)?;
                (path, size)
            }
            None => ([0; MAX_PATH], 0),
        };
        Ok(unsafe {
            callback(
                process.host_context,
                operation,
                from.as_ptr(),
                from_size,
                to_path.as_ptr(),
                to_size,
                argument,
            )
        })
    })();
    Some(result.unwrap_or_else(|error| error))
}

pub(super) fn readlink(process: &Process, frame: &TrapFrame, at: bool) -> Option<Result<u64, u32>> {
    let callback = process.file_readlink?;
    let copy_out = process.copy_out?;
    let args = frame.arguments;
    let (fd, path_addr, buf_addr, buf_size) = if at {
        (args[0] as i32, args[1], args[2], args[3] as usize)
    } else {
        (AT_FDCWD, args[0], args[1], args[2] as usize)
    };
    if buf_size == 0 {
        return Some(Err(EINVAL));
    }
    Some((|| {
        let mut raw = [0u8; MAX_PATH];
        let raw_len = read_path(process, path_addr, &mut raw)?;
        let (resolved, resolved_len) = fstatat_path(process, fd, &raw[..raw_len])?;
        let mut target = [0u8; MAX_PATH];
        let mut count = 0usize;
        let error = unsafe {
            callback(
                process.host_context,
                resolved.as_ptr(),
                resolved_len,
                target.as_mut_ptr(),
                target.len().min(buf_size),
                &mut count,
            )
        };
        if error != 0 {
            return Err(error);
        }
        let n = count.min(buf_size).min(target.len());
        let copy_err = unsafe { copy_out(process.host_context, buf_addr, target.as_ptr(), n) };
        if copy_err != 0 {
            return Err(copy_err);
        }
        Ok(n as u64)
    })())
}

pub(super) fn seek(process: &Process, frame: &TrapFrame) -> Option<Result<u64, u32>> {
    let callback = process.file_seek?;
    let guest = match u32::try_from(frame.arguments[0]) {
        Ok(guest) => guest,
        Err(_) => return Some(Err(EBADF)),
    };
    let Some(host) = process.files.host(guest) else {
        return Some(Err(EBADF));
    };
    if frame.arguments[2] > 2 {
        return Some(Err(EINVAL));
    }
    let mut position = 0i64;
    let error = unsafe {
        callback(
            process.host_context,
            host,
            frame.arguments[1] as i64,
            frame.arguments[2] as u32,
            &mut position,
        )
    };
    if error != 0 {
        return Some(Err(error));
    }
    if position < 0 {
        return Some(Err(EINVAL));
    }
    Some(Ok(position as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn access_checks_the_read_only_mount_and_preserves_lookup_errors() {
        let mut host = host(b"/Bundle.app");
        let process = process(&mut host);
        let mut frame = frame(33, [0x100, 4, 0, 0, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        frame.arguments[1] = 2;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 13);
        host.error = 2;
        frame.arguments[1] = 0;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 2);
        let calls = host.calls.load(Ordering::Relaxed);
        frame.arguments[1] = 8;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 22);
        assert_eq!(host.calls.load(Ordering::Relaxed), calls);
    }

    #[test]
    fn directory_reads_copy_darwin_records_cookies_and_extended_eof() {
        struct Directory {
            bytes: [u8; 8192],
            cookie: i64,
            calls: usize,
            eof: bool,
        }
        unsafe extern "C" fn read(
            context: *const c_void,
            fd: i32,
            output: *mut u8,
            capacity: usize,
            count: *mut usize,
            cookie: *mut i64,
        ) -> u32 {
            assert_eq!(fd, 91);
            assert_eq!(capacity, 4096);
            let state = &mut *(context as *mut Directory);
            state.calls += 1;
            *cookie = 17;
            *count = if state.eof { 0 } else { 32 };
            if !state.eof {
                std::ptr::write_bytes(output, 0, 32);
                let bytes = std::slice::from_raw_parts_mut(output, 32);
                bytes[16..18].copy_from_slice(&32u16.to_le_bytes());
                bytes[18..20].copy_from_slice(&3u16.to_le_bytes());
                bytes[20] = 8;
                bytes[21..24].copy_from_slice(b"one");
            }
            0
        }
        unsafe extern "C" fn put(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            let state = &mut *(context as *mut Directory);
            if address == 0x4000 && size == 8 {
                std::ptr::copy_nonoverlapping(
                    data,
                    (&mut state.cookie as *mut i64).cast::<u8>(),
                    8,
                );
            } else if address >= 0x1000 && address - 0x1000 + size as u64 <= 8192 {
                std::ptr::copy_nonoverlapping(
                    data,
                    state.bytes.as_mut_ptr().add((address - 0x1000) as usize),
                    size,
                );
            } else {
                return 14;
            }
            0
        }
        let mut state = Directory {
            bytes: [0xff; 8192],
            cookie: -1,
            calls: 0,
            eof: false,
        };
        let mut process = Process::new(1, 0, 2);
        process.host_context = (&mut state as *mut Directory).cast();
        process.read_directory = Some(read);
        process.copy_out = Some(put);
        assert_eq!(process.files.insert(91), Some(3));
        let mut frame = frame(344, [3, 0x1000, 8192, 0x4000, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 32);
        assert_eq!(state.cookie, 17);
        assert_eq!(&state.bytes[21..25], b"one\0");
        assert_eq!(&state.bytes[8188..], &[0; 4]);
        assert_eq!(state.bytes[32], 0xff);
        state.eof = true;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        assert_eq!(&state.bytes[8188..], &[1, 0, 0, 0]);
        frame.arguments[0] = 91;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 9);
        frame.arguments[0] = 3;
        frame.arguments[3] = 0;
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 14);
        assert_eq!(state.calls, 2);
    }

    #[test]
    fn nocancel_open_close_and_path_queries_share_descriptor_ownership() {
        unsafe extern "C" fn open(
            context: *const c_void,
            _: i32,
            path: *const u8,
            size: usize,
            _: u32,
            _: u32,
            descriptor: *mut i32,
        ) -> u32 {
            let host = &mut *(context as *mut Host);
            assert_eq!(std::slice::from_raw_parts(path, size), b"/x");
            host.calls.fetch_add(1, Ordering::Relaxed);
            *descriptor = 91;
            0
        }
        unsafe extern "C" fn close(_: *const c_void, descriptor: i32) -> u32 {
            assert_eq!(descriptor, 91);
            0
        }
        unsafe extern "C" fn put(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size != 3 {
                return 14;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        let mut host = Host {
            path_size: 2,
            ..Default::default()
        };
        host.path[..2].copy_from_slice(b"/x");
        let mut process = process(&mut host);
        process.open = Some(open);
        process.close = Some(close);
        process.copy_out = Some(put);
        for number in [5, 398, 463, 464] {
            let arguments = if matches!(number, 463 | 464) {
                [(-2i64) as u64, 0x100, 0, 0, 0, 0, 0, 0]
            } else {
                [0x100, 0, 0, 0, 0, 0, 0, 0]
            };
            let mut frame = TrapFrame {
                number,
                arguments,
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!((frame.number, frame.result[0]), (number, 3));
            for number in [92, 406] {
                let mut frame = TrapFrame {
                    number,
                    arguments: [3, 50, 0x300, 0, 0, 0, 0, 0],
                    ..Default::default()
                };
                assert!(process.dispatch(&mut frame));
                assert_eq!(frame.result[0], 0);
                assert_eq!(&host.output[..3], b"/x\0");
            }
            let mut frame = TrapFrame {
                number: 399,
                arguments: [3, 0, 0, 0, 0, 0, 0, 0],
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], 0);
            assert!(process.files.host(3).is_none());
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn file_io_uses_guest_handles_and_preserves_position_for_pread() {
        struct IoHost {
            output: [u8; 32],
            position: i64,
            calls: usize,
            error: u32,
        }
        unsafe extern "C" fn get(
            context: *const c_void,
            fd: i32,
            output: *mut u8,
            size: usize,
            offset: i64,
            count: *mut usize,
        ) -> u32 {
            assert_eq!(fd, 91);
            let host = &mut *(context as *mut IoHost);
            host.calls += 1;
            if host.error != 0 {
                return host.error;
            }
            let position = if offset == -1 { host.position } else { offset } as usize;
            let data = b"abcdef";
            let size = size.min(data.len().saturating_sub(position));
            if size != 0 {
                std::ptr::copy_nonoverlapping(data.as_ptr().add(position), output, size);
            }
            *count = size;
            if offset == -1 {
                host.position += size as i64;
            }
            0
        }
        unsafe extern "C" fn seek(
            context: *const c_void,
            fd: i32,
            offset: i64,
            whence: u32,
            output: *mut i64,
        ) -> u32 {
            assert_eq!(fd, 91);
            let host = &mut *(context as *mut IoHost);
            host.calls += 1;
            let position = match whence {
                0 => offset,
                1 => host.position + offset,
                2 => 6 + offset,
                _ => return 22,
            };
            if position < 0 {
                return 22;
            }
            host.position = position;
            *output = position;
            0
        }
        unsafe extern "C" fn put(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size > 32 {
                return 14;
            }
            let host = &mut *(context as *mut IoHost);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        let mut host = IoHost {
            output: [0; 32],
            position: 0,
            calls: 0,
            error: 0,
        };
        let mut process = Process::new(1, 0, 2);
        process.host_context = (&mut host as *mut IoHost).cast();
        process.file_read = Some(get);
        process.file_seek = Some(seek);
        process.copy_out = Some(put);
        assert_eq!(process.files.insert(91), Some(3));
        for number in [3, 396] {
            host.position = 0;
            let mut frame = TrapFrame {
                number,
                arguments: [3, 0x300, 3, 0, 0, 0, 0, 0],
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!((frame.result[0], frame.nzcv & super::super::CARRY), (3, 0));
            assert_eq!(&host.output[..3], b"abc");
            assert_eq!(host.position, 3);
        }
        for number in [153, 414] {
            let mut frame = TrapFrame {
                number,
                arguments: [3, 0x300, 2, 1, 0, 0, 0, 0],
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], 2);
            assert_eq!(&host.output[..2], b"bc");
            assert_eq!(host.position, 3);
        }
        let mut frame = TrapFrame {
            number: 199,
            arguments: [3, (-1i64) as u64, 2, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 5);
        let mut frame = TrapFrame {
            number: 3,
            arguments: [3, 0x300, 32, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 1);
        assert_eq!(host.output[0], b'f');
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 0);
        let calls = host.calls;
        for (number, arguments, error) in [
            (3, [91, 0x300, 1, 0, 0, 0, 0, 0], 9),
            (3, [3, 0, 1, 0, 0, 0, 0, 0], 14),
            (153, [3, 0x300, 1, u64::MAX, 0, 0, 0, 0], 22),
            (199, [3, 0, 3, 0, 0, 0, 0, 0], 22),
        ] {
            let mut frame = TrapFrame {
                number,
                arguments,
                ..Default::default()
            };
            assert!(process.dispatch(&mut frame));
            assert_eq!(frame.result[0], error);
            assert_ne!(frame.nzcv & super::super::CARRY, 0);
        }
        assert_eq!(host.calls, calls);
        host.error = 5;
        let original = host.output;
        let mut frame = TrapFrame {
            number: 3,
            arguments: [3, 0x300, 1, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        assert!(process.dispatch(&mut frame));
        assert_eq!(frame.result[0], 5);
        assert_eq!(host.output, original);
    }

    struct Host {
        path: [u8; 64],
        path_size: usize,
        expected: [u8; 64],
        expected_size: usize,
        output: [u8; STAT64_SIZE],
        parent: AtomicU32,
        flags: AtomicU32,
        calls: AtomicU32,
        error: u32,
    }

    impl Default for Host {
        fn default() -> Self {
            Self {
                path: [0; 64],
                path_size: 0,
                expected: [0; 64],
                expected_size: 0,
                output: [0; STAT64_SIZE],
                parent: AtomicU32::new(0),
                flags: AtomicU32::new(0),
                calls: AtomicU32::new(0),
                error: 0,
            }
        }
    }

    unsafe extern "C" fn read(
        context: *const c_void,
        address: u64,
        out: *mut u8,
        size: usize,
    ) -> u32 {
        let host = &*(context as *const Host);
        let index = address.wrapping_sub(0x100) as usize;
        if size != 1 || index > host.path_size {
            return EFAULT;
        }
        *out = host.path[index];
        0
    }

    unsafe extern "C" fn write(
        context: *const c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        if address != 0x300 || size != STAT64_SIZE {
            return EFAULT;
        }
        let host = &mut *(context as *mut Host);
        std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
        0
    }

    unsafe extern "C" fn get_stat(
        context: *const c_void,
        parent: i32,
        path: *const u8,
        path_size: usize,
        flags: u32,
        output: *mut u8,
        output_size: usize,
    ) -> u32 {
        let host = &mut *(context as *mut Host);
        host.calls.fetch_add(1, Ordering::Relaxed);
        host.parent.store(parent as u32, Ordering::Relaxed);
        host.flags.store(flags, Ordering::Relaxed);
        if host.error != 0 {
            return host.error;
        }
        if output_size != STAT64_SIZE {
            return EFAULT;
        }
        if !path.is_null() {
            let path = std::slice::from_raw_parts(path, path_size);
            assert_eq!(path, &host.expected[..host.expected_size]);
        }
        std::ptr::write_bytes(output, 0x5a, output_size);
        0
    }

    fn process(host: &mut Host) -> Process {
        let mut process = Process::new(1, 0, 2);
        process.host_context = (host as *mut Host).cast();
        process.copy_in = Some(read);
        process.copy_out = Some(write);
        process.file_stat = Some(get_stat);
        process
    }

    fn host(path: &[u8]) -> Host {
        let mut host = Host::default();
        host.path[..path.len()].copy_from_slice(path);
        host.path_size = path.len();
        host.expected[..path.len()].copy_from_slice(path);
        host.expected_size = path.len();
        host
    }

    fn frame(number: i32, arguments: [u64; 8]) -> TrapFrame {
        TrapFrame {
            number: number.into(),
            arguments,
            nzcv: 0xf000_0000,
            ..Default::default()
        }
    }

    #[test]
    fn positioned_file_write_uses_a_guest_owned_file_and_checked_bytes() {
        unsafe extern "C" fn read_test(
            _: *const c_void,
            address: u64,
            bytes: *mut u8,
            size: usize,
        ) -> u32 {
            if address != 0x100 || size > 2 {
                return EFAULT;
            }
            std::ptr::copy_nonoverlapping(b"ok".as_ptr(), bytes, size);
            0
        }
        unsafe extern "C" fn write_test(
            _: *const c_void,
            descriptor: i32,
            bytes: *const u8,
            size: usize,
            offset: i64,
            count: *mut usize,
        ) -> u32 {
            assert_eq!((descriptor, offset), (43, 9));
            assert_eq!(std::slice::from_raw_parts(bytes, size), b"ok");
            *count = size;
            0
        }
        let mut process = Process::new(1, 0, 2);
        process.copy_in = Some(read_test);
        process.file_write = Some(write_test);
        let file = process.files.insert(43).unwrap() as u64;
        let socket = process.files.insert_socket(44).unwrap() as u64;
        for (fd, address, result, failed) in [
            (file, 0x100, 2, false),
            (file, 0x999, EFAULT as u64, true),
            (43, 0x100, EBADF as u64, true),
            (socket, 0x100, EBADF as u64, true),
        ] {
            let mut trap = frame(415, [fd, address, 2, 9, 0, 0, 0, 0]);
            assert!(process.dispatch(&mut trap));
            assert_eq!(trap.result[0], result);
            assert_eq!(trap.nzcv & super::super::CARRY != 0, failed);
        }
    }

    #[test]
    fn data_mount_getattrlist_preserves_missing_files_and_reports_supported_attributes() {
        unsafe extern "C" fn read_attributes(
            context: *const c_void,
            address: u64,
            out: *mut u8,
            size: usize,
        ) -> u32 {
            if !matches!(address, 0x200 | 0x230) || size != 24 {
                return read(context, address, out, size);
            }
            let mut list = [0u8; 24];
            list[0] = 5;
            let request = if address == 0x200 {
                0x8002_0000_u32
            } else {
                0x0802_0008
            };
            list[4..8].copy_from_slice(&request.to_le_bytes());
            if address == 0x230 {
                list[16] = 1;
            }
            std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len());
            0
        }
        unsafe extern "C" fn save_attributes(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size > STAT64_SIZE {
                return EFAULT;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        unsafe extern "C" fn mutate_test(
            _: *const c_void,
            _: u32,
            _: *const u8,
            _: usize,
            _: *const u8,
            _: usize,
            _: u32,
        ) -> u32 {
            13
        }
        let path = format!("{}/Documents/tasks.json", crate::bootstrap::GUEST_DATA_HOME);
        let mut host = host(path.as_bytes());
        let mut process = process(&mut host);
        process.copy_in = Some(read_attributes);
        process.copy_out = Some(save_attributes);
        process.file_mutate = Some(mutate_test);
        let mut trap = frame(220, [0x100, 0x200, 0x300, 28, 0, 0, 0, 0]);
        host.error = ENOENT;
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], ENOENT as u64);
        host.error = 0;
        assert!(process.dispatch(&mut trap));
        assert_eq!(trap.result[0], 0);
        assert_eq!(u32::from_le_bytes(host.output[..4].try_into().unwrap()), 28);
        assert_eq!(
            u32::from_le_bytes(host.output[4..8].try_into().unwrap()),
            0x8002_0000
        );
        assert_eq!(
            u32::from_le_bytes(host.output[24..28].try_into().unwrap()),
            0x5a5a & 0o7777
        );
        let mut full_path = frame(
            220,
            [0x100, 0x230, 0x300, STAT64_SIZE as u64, 0x2001, 0, 0, 0],
        );
        assert!(process.dispatch(&mut full_path));
        assert_eq!(full_path.result[0], 0);
        let offset = u32::from_le_bytes(host.output[12..16].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(host.output[16..20].try_into().unwrap()) as usize;
        assert_eq!(
            &host.output[12 + offset..12 + offset + length - 1],
            path.as_bytes()
        );
        assert_eq!(host.output[12 + offset + length - 1], 0);
        assert_eq!(
            u32::from_le_bytes(host.output[20..24].try_into().unwrap()),
            0x5a5a
        );
    }

    #[test]
    fn system_path_getattrlist_returns_enotsup_for_realpath_attrs_and_serves_full_path() {
        unsafe extern "C" fn read_attributes(
            context: *const c_void,
            address: u64,
            out: *mut u8,
            size: usize,
        ) -> u32 {
            if !matches!(address, 0x200 | 0x230) || size != 24 {
                return read(context, address, out, size);
            }
            let mut list = [0u8; 24];
            list[0] = 5;
            let request = if address == 0x200 {
                0x0000_002b_u32 // realpath: NAME | DEVID | OBJTYPE | OBJID
            } else {
                0x0800_8008_u32 // OBJTYPE | OWNER | FULL_PATH
            };
            list[4..8].copy_from_slice(&request.to_le_bytes());
            std::ptr::copy_nonoverlapping(list.as_ptr(), out, list.len());
            0
        }
        unsafe extern "C" fn save_attributes(
            context: *const c_void,
            address: u64,
            data: *const u8,
            size: usize,
        ) -> u32 {
            if address != 0x300 || size > STAT64_SIZE {
                return EFAULT;
            }
            let host = &mut *(context as *mut Host);
            std::ptr::copy_nonoverlapping(data, host.output.as_mut_ptr(), size);
            0
        }
        let path = b"/System/Library/Fonts/PingFangUI.ttc";
        let mut host = host(path);
        let mut process = process(&mut host);
        process.copy_in = Some(read_attributes);
        process.copy_out = Some(save_attributes);

        // realpath's getattrlist query must return ENOTSUP (45), not ENOSYS (78),
        // so Darwin realpath falls back to lstat() instead of returning NULL.
        let mut realpath_call = frame(220, [0x100, 0x200, 0x300, STAT64_SIZE as u64, 1, 0, 0, 0]);
        assert!(process.dispatch(&mut realpath_call));
        assert_eq!(realpath_call.result[0], 45);
        assert_ne!(realpath_call.nzcv & super::super::CARRY, 0);

        // Supported attributes on system paths succeed and report root owner (0).
        let mut full_path = frame(220, [0x100, 0x230, 0x300, STAT64_SIZE as u64, 1, 0, 0, 0]);
        assert!(process.dispatch(&mut full_path));
        assert_eq!(full_path.result[0], 0);
        assert_eq!(full_path.nzcv & super::super::CARRY, 0);
        assert_eq!(u32::from_le_bytes(host.output[8..12].try_into().unwrap()), 0);
        let offset = u32::from_le_bytes(host.output[12..16].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(host.output[16..20].try_into().unwrap()) as usize;
        assert_eq!(&host.output[12 + offset..12 + offset + length - 1], path);
    }

    #[test]
    fn stat64_reads_the_virtual_path_and_copies_darwin_bytes() {
        let mut host = host(b"/usr/lib/dyld");
        let process = process(&mut host);
        let mut frame = frame(338, [0x100, 0x300, 0, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 338), Some(0));
        assert_eq!(host.calls.load(Ordering::Relaxed), 1);
        assert_eq!(host.parent.load(Ordering::Relaxed), u32::MAX);
        assert_eq!(host.flags.load(Ordering::Relaxed), 0);
        assert!(host.output.iter().all(|byte| *byte == 0x5a));
        frame.number = 340;
        assert!(process.dispatch(&mut frame));
        assert_eq!((frame.result[0], frame.nzcv & super::super::CARRY), (0, 0));
        frame.arguments[1] = 0x301;
        assert_eq!(stat(&process, &frame, 338), Some(EFAULT));
    }

    #[test]
    fn fstatat_combines_only_registered_guest_paths_and_rejects_flags() {
        let mut host = host(b"libSystem.B.dylib");
        let expected = b"/usr/lib/libSystem.B.dylib";
        host.expected[..expected.len()].copy_from_slice(expected);
        host.expected_size = expected.len();
        let process = process(&mut host);
        assert_eq!(process.files.insert_path(33, b"/usr/lib"), Some(3));
        let mut frame = frame(470, [3, 0x100, 0x300, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 470), Some(0));
        assert_eq!(host.parent.load(Ordering::Relaxed), u32::MAX);
        frame = self::frame(470, [3, 0x100, 0x300, 0x20, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 470), Some(EINVAL));
        frame = self::frame(470, [9, 0x100, 0x300, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 470), Some(EBADF));
    }

    #[test]
    fn fstat_uses_the_host_descriptor_and_errors_do_not_touch_guest_output() {
        let mut host = host(b"/unused");
        host.output.fill(0xa5);
        let process = process(&mut host);
        assert_eq!(process.files.insert_path(33, b"/usr/lib/dyld"), Some(3));
        let frame = frame(339, [3, 0x300, 0, 0, 0, 0, 0, 0]);
        assert_eq!(stat(&process, &frame, 339), Some(0));
        assert_eq!(host.parent.load(Ordering::Relaxed), 33);
        assert!(host.output.iter().all(|byte| *byte == 0x5a));
        host.output.fill(0xa5);
        host.error = 13;
        assert_eq!(stat(&process, &frame, 339), Some(13));
        assert!(host.output.iter().all(|byte| *byte == 0xa5));
    }

    #[test]
    fn faccessat_accepts_foundation_flags_and_ignores_fd_for_absolute_paths() {
        let mut host = host(b"/System/Library/Colors.car");
        let process = process(&mut host);
        for fd in [AT_FDCWD as u64, 999] {
            let mut call = frame(466, [fd, 0x100, 0, 0x30, 0, 0, 0, 0]);
            assert!(process.dispatch(&mut call));
            assert_eq!(call.result[0], 0);
            assert_eq!(call.nzcv & super::super::CARRY, 0);
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn faccessat_resolves_registered_paths_and_preserves_read_only_policy() {
        let mut host = host(b"Colors.car");
        let expected = b"/System/Library/Colors.car";
        host.expected[..expected.len()].copy_from_slice(expected);
        host.expected_size = expected.len();
        let process = process(&mut host);
        assert_eq!(process.files.insert_path(33, b"/System/Library"), Some(3));
        for (mode, error) in [(0, 0), (4, 0), (2, 13)] {
            let mut call = frame(466, [3, 0x100, mode, 0x30, 0, 0, 0, 0]);
            assert!(process.dispatch(&mut call));
            assert_eq!(call.result[0], error);
            assert_eq!(call.nzcv & super::super::CARRY != 0, error != 0);
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn faccessat_rejects_bad_descriptors_flags_modes_and_guest_pointers() {
        let mut host = host(b"Colors.car");
        let process = process(&mut host);
        for (args, error) in [
            ([99, 0x100, 0, 0, 0, 0, 0, 0], EBADF),
            ([AT_FDCWD as u64, 0x100, 0, 0x40, 0, 0, 0, 0], EINVAL),
            ([AT_FDCWD as u64, 0x100, 8, 0, 0, 0, 0, 0], EINVAL),
            ([AT_FDCWD as u64, 0, 0, 0, 0, 0, 0, 0], EFAULT),
        ] {
            let mut call = frame(466, args);
            assert!(process.dispatch(&mut call));
            assert_eq!(call.result[0], error as u64);
            assert_ne!(call.nzcv & super::super::CARRY, 0);
        }
        assert_eq!(host.calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn faccessat_propagates_host_lookup_errors() {
        let mut host = host(b"/missing.car");
        host.error = ENOENT;
        let process = process(&mut host);
        let mut call = frame(466, [AT_FDCWD as u64, 0x100, 0, 0x30, 0, 0, 0, 0]);
        assert!(process.dispatch(&mut call));
        assert_eq!(call.result[0], ENOENT as u64);
        assert_ne!(call.nzcv & super::super::CARRY, 0);
        assert_eq!(host.calls.load(Ordering::Relaxed), 1);
    }
}
