//! `guiro launch` on Windows (batch 12 task 5): the process is created
//! suspended, the probe DLL is loaded into it by a remote thread that runs
//! `LoadLibraryW`, and only then does the program run — so the probe's
//! startup hook is in place before the application creates its
//! `QCoreApplication`, as `LD_PRELOAD` does on Linux. The probe answers on
//! the named pipe of §9.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use guiro_core::{Error, ErrorCode, Result};
use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows::Win32::System::Threading::{
    CreateRemoteThread, GetExitCodeThread, OpenThread, ResumeThread, THREAD_SUSPEND_RESUME,
    WaitForSingleObject,
};
use windows::core::{s, w};

use crate::pe::{MACHINE_AMD64, MACHINE_ARM64, MACHINE_I386, read_pe};
use crate::pipe::{PipeTransport, pipes};
use crate::protocol::{Hello, Transport, hello_request, parse_reply};
pub use crate::start::{Launched, ProbeChoice};
use crate::start::{choose, log_tail};

/// `CREATE_SUSPENDED`; `CREATE_NEW_PROCESS_GROUP`: Ctrl+C in guiro's
/// console does not reach the application.
const CREATE_SUSPENDED: u32 = 0x0000_0004;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// How long the remote `LoadLibraryW` may take: it runs the process's own
/// loader initialisation first (the imports of the executable, Qt's DLLs).
const LOAD_TIMEOUT: Duration = Duration::from_secs(20);

/// The program as `CreateProcess` would find it: a path as given (relative
/// to `cwd`), else `PATH` with `.exe` added when there is no extension. A bare
/// name is not looked for in `cwd`: that may be a folder of downloads or of
/// somebody's project, with a program of that name in it.
fn resolve(program: &str, cwd: Option<&Path>) -> Result<PathBuf> {
    let given = Path::new(program);
    let with_exe = |path: PathBuf| -> Option<PathBuf> {
        if path.is_file() {
            return Some(path);
        }
        if path.extension().is_none() {
            let exe = path.with_extension("exe");
            return exe.is_file().then_some(exe);
        }
        None
    };
    if given.components().count() > 1 || given.is_absolute() {
        let path = match cwd {
            Some(dir) if given.is_relative() => dir.join(given),
            _ => given.to_path_buf(),
        };
        return with_exe(path).ok_or_else(|| Error::not_found(format!("{program}: no such file")));
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .find_map(|dir| with_exe(dir.join(program)))
        .ok_or_else(|| {
            Error::not_found(format!("{program} is not in PATH"))
                .with_fix("give the path to the executable")
        })
}

/// Starts `command` and, with a probe, waits up to `timeout` for it to
/// answer.
pub fn launch(command: &[String], choice: ProbeChoice, timeout: Duration) -> Result<Launched> {
    launch_in(command, choice, timeout, &[], None)
}

/// [`launch`] with variables added to the environment and another working
/// directory (§10.3 `launch`).
pub fn launch_in(
    command: &[String],
    choice: ProbeChoice,
    timeout: Duration,
    env: &[(String, String)],
    cwd: Option<&Path>,
) -> Result<Launched> {
    let (program, args) = command
        .split_first()
        .ok_or_else(|| Error::usage("`launch` needs a command after `--`"))?;
    let program = resolve(program, cwd)?;
    let (qt, probe, mut note) = choose(&program, choice)?;
    let probe = match probe {
        Some(build) => match same_machine(&program) {
            Ok(()) => Some(build),
            Err(err) if choice == ProbeChoice::Qt5 => return Err(err),
            Err(err) => {
                note = Some(format!("started without a probe: {}", err.message));
                None
            }
        },
        None => None,
    };

    let (log, out) = guiro_core::launch_log()?;
    let err = out
        .try_clone()
        .map_err(|err| Error::internal(format!("log file: {err}")))?;
    let mut cmd = Command::new(&program);
    for name in guiro_core::SECRET_ENV {
        cmd.env_remove(name);
    }
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .envs(env.iter().map(|(key, value)| (key, value)));
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let flags = CREATE_NEW_PROCESS_GROUP | if probe.is_some() { CREATE_SUSPENDED } else { 0 };
    cmd.creation_flags(flags);
    keep_std_handles();
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::not_found(format!("cannot start {}: {err}", program.display())))?;
    let pid = child.id();
    let mut launched = Launched {
        pid,
        program: program.clone(),
        qt,
        probe,
        hello: None,
        log: log.clone(),
        note,
    };
    let Some(build) = &launched.probe else {
        return Ok(launched);
    };
    if let Err(err) = inject(&child, &build.path).and_then(|()| resume(pid)) {
        let _ = child.kill();
        return Err(err);
    }
    launched.hello = Some(wait_hello(&mut child, &program, &log, timeout)?);
    Ok(launched)
}

/// The application gets none of guiro's own standard handles. `Command`
/// creates it inheriting every inheritable handle, and the pipe a caller
/// reads guiro's output from usually is one: the caller (an SDK,
/// `$(guiro launch …)`) then waits for the application to exit, not for guiro.
fn keep_std_handles() {
    let handles = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    for raw in handles {
        if !raw.is_null() {
            // SAFETY: a handle of this process or an invalid one, which the
            // call rejects; nothing else changes.
            let _ = unsafe {
                SetHandleInformation(HANDLE(raw), HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0))
            };
        }
    }
}

/// The probe is a 64-bit DLL loaded through this process's `LoadLibraryW`
/// address, which is the same in another process only of the same
/// architecture.
fn same_machine(program: &Path) -> Result<()> {
    let bytes = std::fs::read(program)
        .map_err(|err| Error::not_found(format!("cannot read {}: {err}", program.display())))?;
    let ours = if cfg!(target_arch = "aarch64") {
        MACHINE_ARM64
    } else {
        MACHINE_AMD64
    };
    match read_pe(&bytes)? {
        Some(pe) if pe.machine == ours => Ok(()),
        Some(pe) => Err(Error::unsupported(format!(
            "{} is a {} program and the probe is built for {}",
            program.display(),
            machine_name(pe.machine),
            machine_name(ours)
        ))),
        None => Err(Error::usage(format!(
            "{} is not a Windows executable",
            program.display()
        ))),
    }
}

fn machine_name(machine: u16) -> &'static str {
    match machine {
        MACHINE_AMD64 => "x64",
        MACHINE_I386 => "32-bit x86",
        MACHINE_ARM64 => "ARM64",
        _ => "another architecture's",
    }
}

/// Loads `dll` into the suspended `child`: its path is written into the
/// process and a remote thread runs `LoadLibraryW` on it.
pub(crate) fn inject(child: &Child, dll: &Path) -> Result<()> {
    let process = HANDLE(child.as_raw_handle());
    let path: Vec<u16> = dll
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let bytes = path.len() * 2;
    let fail = |what: &str, err: windows::core::Error| {
        Error::internal(format!("injecting the probe: {what}: {}", err.message()))
    };
    // SAFETY: `process` is the child's handle with full access (it was
    // created by this process); the remote buffer is freed before returning,
    // the thread handle is closed.
    unsafe {
        let kernel32 = GetModuleHandleW(w!("kernel32.dll")).map_err(|err| fail("kernel32", err))?;
        let load = GetProcAddress(kernel32, s!("LoadLibraryW"))
            .ok_or_else(|| Error::internal("injecting the probe: no LoadLibraryW"))?;
        let remote = VirtualAllocEx(
            process,
            None,
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            return Err(Error::internal(
                "injecting the probe: no memory in the new process",
            ));
        }
        let result = (|| {
            WriteProcessMemory(process, remote, path.as_ptr().cast(), bytes, None)
                .map_err(|err| fail("writing the path", err))?;
            let start: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 =
                std::mem::transmute(load);
            let thread = CreateRemoteThread(process, None, 0, Some(start), Some(remote), 0, None)
                .map_err(|err| fail("the remote thread", err))?;
            let waited = WaitForSingleObject(
                thread,
                u32::try_from(LOAD_TIMEOUT.as_millis()).unwrap_or(u32::MAX),
            );
            let mut code = 0u32;
            let read = GetExitCodeThread(thread, &raw mut code);
            let _ = CloseHandle(thread);
            if waited != WAIT_OBJECT_0 {
                return Err(Error::new(
                    ErrorCode::Timeout,
                    format!(
                        "loading the probe did not finish in {} s",
                        LOAD_TIMEOUT.as_secs()
                    ),
                ));
            }
            read.map_err(|err| fail("the result of LoadLibraryW", err))?;
            // The low 32 bits of the module handle; 0 is a failed load.
            if code == 0 {
                return Err(Error::internal(format!(
                    "the application could not load {} (a DLL it needs is missing, or it was \
                     built for another Qt)",
                    dll.display()
                ))
                .with_fix(
                    "the probe needs the application's own Qt5Core.dll, Qt5Gui.dll, \
                     Qt5Widgets.dll, Qt5Network.dll, Qt5Qml.dll and Qt5Quick.dll and the \
                     MSVC runtime it was built with",
                ));
            }
            Ok(())
        })();
        let _ = VirtualFreeEx(process, remote, 0, MEM_RELEASE);
        result
    }
}

/// Resumes every thread of `pid` (a suspended process has one, the main
/// thread; `Child` does not hand out its handle).
pub(crate) fn resume(pid: u32) -> Result<()> {
    // SAFETY: a snapshot of threads, walked and closed; each thread handle
    // is closed after resuming.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)
            .map_err(|err| Error::internal(format!("listing threads: {}", err.message())))?;
        let mut entry = THREADENTRY32 {
            dwSize: u32::try_from(std::mem::size_of::<THREADENTRY32>()).unwrap_or(28),
            ..Default::default()
        };
        let mut resumed = 0;
        let mut more = Thread32First(snapshot, &raw mut entry).is_ok();
        while more {
            if entry.th32OwnerProcessID == pid
                && let Ok(thread) = OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID)
            {
                if ResumeThread(thread) != u32::MAX {
                    resumed += 1;
                }
                let _ = CloseHandle(thread);
            }
            more = Thread32Next(snapshot, &raw mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        if resumed == 0 {
            return Err(Error::internal(format!(
                "could not resume the main thread of pid {pid}"
            )));
        }
    }
    Ok(())
}

fn wait_hello(child: &mut Child, program: &Path, log: &Path, timeout: Duration) -> Result<Hello> {
    let pid = child.id();
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(crate::start::exited_early(program, &status, log, &[]));
        }
        for (toolkit, found, path) in pipes() {
            if toolkit != "qt5" || found != pid {
                continue;
            }
            let Ok(mut transport) = PipeTransport::connect(&path, pid) else {
                continue;
            };
            if let Ok(hello) = transport
                .request(&hello_request())
                .and_then(|line| parse_reply::<Hello>(&line))
            {
                return Ok(hello);
            }
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                ErrorCode::Timeout,
                format!(
                    "pid {pid} runs, but its probe did not answer in {} ms; its output ({}):\n{}",
                    timeout.as_millis(),
                    log.display(),
                    log_tail(log)
                ),
            )
            .with_fix(
                "an application that creates no QCoreApplication never starts the probe; \
                 close it if it should not keep running",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
    };

    use super::*;

    fn modules(pid: u32) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: a module snapshot of a live process, walked and closed.
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, pid) else {
                return out;
            };
            let mut entry = MODULEENTRY32W {
                dwSize: u32::try_from(std::mem::size_of::<MODULEENTRY32W>()).unwrap(),
                ..Default::default()
            };
            let mut more = Module32FirstW(snapshot, &raw mut entry).is_ok();
            while more {
                let len = entry.szModule.iter().position(|&u| u == 0).unwrap_or(0);
                out.push(String::from_utf16_lossy(&entry.szModule[..len]).to_lowercase());
                more = Module32NextW(snapshot, &raw mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
        out
    }

    /// The injection itself, without Qt: a system DLL the program never
    /// loads on its own goes into a suspended `ping`, which then runs.
    #[test]
    fn a_dll_goes_into_a_suspended_process() {
        let mut child = Command::new("ping")
            .args(["-n", "3", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_SUSPENDED)
            .spawn()
            .unwrap();
        let dll = PathBuf::from(r"C:\Windows\System32\dbghelp.dll");
        inject(&child, &dll).unwrap();
        resume(child.id()).unwrap();
        let loaded = modules(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(loaded.iter().any(|m| m == "dbghelp.dll"), "{loaded:?}");
    }

    #[test]
    fn a_missing_dll_is_an_error_not_a_hang() {
        let mut child = Command::new("ping")
            .args(["-n", "2", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_SUSPENDED)
            .spawn()
            .unwrap();
        let err = inject(&child, Path::new(r"C:\nowhere\guiro_qt5_probe.dll")).unwrap_err();
        let _ = child.kill();
        let _ = child.wait();
        assert!(err.message.contains("could not load"), "{}", err.message);
    }

    #[test]
    fn programs_resolve_through_path() {
        let ping = resolve("ping", None).unwrap();
        assert!(
            ping.ends_with("PING.EXE") || ping.ends_with("ping.exe"),
            "{}",
            ping.display()
        );
        assert_eq!(
            resolve(r"C:\nowhere\x.exe", None).unwrap_err().code,
            ErrorCode::NotFound
        );
        same_machine(&ping).unwrap();
    }

    #[test]
    fn a_bare_name_is_not_taken_from_the_working_directory() {
        let dir = std::env::temp_dir().join(format!("guiro-plant-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ping.exe"), "planted").unwrap();
        std::fs::write(dir.join("guiro-no-such.exe"), "planted").unwrap();
        assert!(!resolve("ping", Some(&dir)).unwrap().starts_with(&dir));
        assert_eq!(
            resolve("guiro-no-such", Some(&dir)).unwrap_err().code,
            ErrorCode::NotFound
        );
        // Named with a path, it is meant.
        assert!(resolve(r".\guiro-no-such.exe", Some(&dir)).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn guiros_own_handles_are_not_handed_down() {
        use windows::Win32::Foundation::GetHandleInformation;
        keep_std_handles();
        let raw = std::io::stdout().as_raw_handle();
        let mut flags = 0u32;
        // SAFETY: `flags` is written by the call.
        if !raw.is_null() && unsafe { GetHandleInformation(HANDLE(raw), &raw mut flags) }.is_ok() {
            assert_eq!(flags & HANDLE_FLAG_INHERIT.0, 0);
        }
    }
}
