//! The rules over made-up machines, with the messages as their programs print them.

use super::*;
use numerobis::pci::Vendor;

fn adapter(vendor: Vendor, name: &str, driver: Option<&str>) -> Adapter {
    Adapter {
        vendor,
        name: name.to_owned(),
        driver: driver.map(str::to_owned),
    }
}

fn windows(vendors: &[Vendor]) -> Environment {
    Environment {
        os: Os::Windows {
            build: 26100,
            arm: false,
        },
        adapters: vendors.iter().map(|&v| adapter(v, "GPU", None)).collect(),
        ram: Some(32 << 30),
        ..Environment::unknown()
    }
}

fn linux(family: Family, adapters: Vec<Adapter>) -> Environment {
    Environment {
        os: Os::Linux,
        distro: Some(Distro {
            name: "Test Linux".to_owned(),
            family,
            steamos: false,
            immutable: false,
        }),
        session: Some(Session {
            kind: SessionKind::Wayland,
            compositor: Compositor::Kde,
            wayland_display: Some("wayland-0".to_owned()),
            x11_display: Some(":0".to_owned()),
        }),
        libc: Libc::Glibc {
            major: 2,
            minor: 35,
        },
        adapters,
        ram: Some(4 << 30),
        ..Environment::unknown()
    }
}

fn ubuntu_amd() -> Environment {
    linux(
        Family::Debian,
        vec![adapter(Vendor::Amd, "", Some("amdgpu"))],
    )
}

fn arch_nvidia(driver: &str) -> Environment {
    linux(
        Family::Arch,
        vec![adapter(Vendor::Nvidia, "", Some(driver))],
    )
}

fn flatpak() -> Environment {
    Environment {
        sandbox: Some(Sandbox::Flatpak(Some("org.example.Melon".to_owned()))),
        ..ubuntu_amd()
    }
}

fn macos() -> Environment {
    Environment {
        os: Os::MacOs,
        ..Environment::unknown()
    }
}

fn device(kind: DeviceKind, name: &str, vendor: Vendor) -> Device {
    Device {
        name: name.to_owned(),
        vendor,
        kind,
        api: GraphicsApi::Vulkan,
    }
}

/// What a case expects: the problem, the explanation's arguments, and texts that must be
/// among the steps and the logs (keys, or a filled-in argument).
struct Case {
    text: &'static str,
    env: Environment,
    problem: Problem,
    args: &'static [&'static str],
    steps: &'static [&'static str],
    logs: &'static [&'static str],
}

fn check_case(case: &Case) {
    let d = diagnose_text(case.text, &case.env)
        .unwrap_or_else(|| panic!("no diagnosis for {:?}", case.text));
    assert_eq!(d.problem, case.problem, "{}", case.text);
    assert_eq!(d.args, case.args, "{}", case.text);
    let has = |steps: &[Step], want: &str| {
        steps
            .iter()
            .any(|s| s.key == want || s.args.iter().any(|a| a == want))
    };
    for want in case.steps {
        assert!(
            has(&d.steps, want),
            "{}: no step {want} in {:?}",
            case.text,
            d.steps
        );
    }
    for want in case.logs {
        assert!(
            has(&d.logs, want),
            "{}: no log {want} in {:?}",
            case.text,
            d.logs
        );
    }
}

const DEVICE_LOST: &str = "vulkan: The logical device has been lost. See <https://registry.khronos.org/vulkan/specs/1.3-extensions/html/vkspec.html#devsandqueues-lost-device>";

#[test]
fn device_lost_points_at_each_systems_log() {
    let mut overlays = windows(&[Vendor::Nvidia]);
    overlays.overlays = vec![Overlay::RivaTuner, Overlay::Obs];
    for case in [
        Case {
            text: DEVICE_LOST,
            env: windows(&[Vendor::Nvidia]),
            problem: Problem::DeviceLost,
            args: &[],
            steps: &["step.driver_nvidia_windows", "step.undo_overclock"],
            logs: &["logs.tdr"],
        },
        Case {
            text: DEVICE_LOST,
            env: ubuntu_amd(),
            problem: Problem::DeviceLost,
            args: &[],
            steps: &["step.update_linux"],
            logs: &["logs.amdgpu"],
        },
        Case {
            text: DEVICE_LOST,
            env: arch_nvidia("nvidia"),
            problem: Problem::DeviceLost,
            args: &[],
            steps: &["step.driver_nvidia_linux"],
            logs: &["logs.nvidia_xid"],
        },
        Case {
            text: DEVICE_LOST,
            env: macos(),
            problem: Problem::DeviceLost,
            args: &[],
            steps: &["step.update_macos"],
            logs: &[],
        },
        Case {
            text: DEVICE_LOST,
            env: Environment::unknown(),
            problem: Problem::DeviceLost,
            args: &[],
            steps: &["step.driver_generic"],
            logs: &[],
        },
        Case {
            text: "Render error: VK_ERROR_DEVICE_LOST",
            env: overlays,
            problem: Problem::DeviceLost,
            args: &[],
            steps: &["step.obs_capture", "RivaTuner Statistics Server"],
            logs: &["logs.tdr"],
        },
    ] {
        check_case(&case);
    }
    let mac = diagnose_text(DEVICE_LOST, &macos()).unwrap();
    assert!(mac.logs.is_empty(), "no journalctl on macOS");
    let win = diagnose_text(DEVICE_LOST, &windows(&[Vendor::Amd])).unwrap();
    assert!(!format!("{win}").contains("journalctl"), "{win}");
}

#[test]
fn memory_tells_vram_from_ram() {
    let mut laptop = windows(&[Vendor::Intel, Vendor::Nvidia]);
    laptop.device = Some(device(
        DeviceKind::Integrated,
        "Intel(R) UHD Graphics",
        Vendor::Intel,
    ));
    for case in [
        Case {
            text: "Render error, frame skipped: vulkan: A device memory allocation has failed",
            env: laptop,
            problem: Problem::OutOfVideoMemory,
            args: &[],
            steps: &[
                "step.close_gpu_apps",
                "step.shared_memory",
                "step.hybrid_windows",
            ],
            logs: &["logs.task_manager"],
        },
        Case {
            text: "vulkan: A host memory allocation has failed",
            env: ubuntu_amd(),
            problem: Problem::OutOfMemory,
            args: &[],
            steps: &["step.close_apps", "4 GiB"],
            logs: &["logs.oom"],
        },
        Case {
            text: "memory allocation of 1048576 bytes failed",
            env: windows(&[Vendor::Amd]),
            problem: Problem::OutOfMemory,
            args: &[],
            steps: &["step.pagefile"],
            logs: &[],
        },
    ] {
        check_case(&case);
    }
}

#[test]
fn vulkan_setup_failures_name_the_package() {
    let mut arm = windows(&[Vendor::Qualcomm]);
    arm.os = Os::Windows {
        build: 26100,
        arm: true,
    };
    for case in [
        Case {
            text: "renderer: vulkan doesn't come up: no Vulkan loader is installed",
            env: ubuntu_amd(),
            problem: Problem::NoVulkanLoader,
            args: &[],
            steps: &[
                "sudo apt install libvulkan1",
                "sudo apt install mesa-vulkan-drivers",
            ],
            logs: &[],
        },
        Case {
            text: "no Vulkan loader is installed",
            env: macos(),
            problem: Problem::NoVulkanLoader,
            args: &[],
            steps: &["step.macos_vulkan"],
            logs: &[],
        },
        Case {
            text: "./melon: error while loading shared libraries: libvulkan.so.1: cannot open shared object file: No such file or directory",
            env: linux(
                Family::Fedora,
                vec![adapter(Vendor::Intel, "", Some("i915"))],
            ),
            problem: Problem::NoVulkanLoader,
            args: &[],
            steps: &["sudo dnf install vulkan-loader"],
            logs: &[],
        },
        Case {
            text: "vulkan: Unable to find a Vulkan driver",
            env: arch_nvidia("nouveau"),
            problem: Problem::NoVulkanDriver,
            args: &[],
            steps: &["step.nouveau"],
            logs: &[],
        },
        Case {
            text: "vulkan: Unable to find a Vulkan driver",
            env: linux(
                Family::Debian,
                vec![adapter(Vendor::Amd, "", Some("radeon"))],
            ),
            problem: Problem::NoVulkanDriver,
            args: &[],
            steps: &["step.radeon_kernel"],
            logs: &[],
        },
        Case {
            text: "vkCreateInstance: Found no drivers!",
            env: arm,
            problem: Problem::NoVulkanDriver,
            args: &[],
            steps: &[
                "step.driver_qualcomm_windows",
                "step.windows_arm_compat_pack",
            ],
            logs: &[],
        },
    ] {
        check_case(&case);
    }
}

#[test]
fn driver_failures() {
    let mut software = ubuntu_amd();
    software.device = Some(device(
        DeviceKind::Software,
        "llvmpipe (LLVM 17.0.6, 256 bits)",
        Vendor::Mesa,
    ));
    for case in [
        Case {
            text: "vulkan: Initialization of an object has failed",
            env: arch_nvidia("nvidia"),
            problem: Problem::DriverBroken,
            args: &[],
            steps: &["step.restart", "step.driver_nvidia_linux"],
            logs: &["logs.nvidia_mismatch"],
        },
        Case {
            text: "no usable Vulkan GPU found",
            env: software,
            problem: Problem::GpuUnsuitable,
            args: &[],
            steps: &["llvmpipe (LLVM 17.0.6, 256 bits)", "step.gpu_old"],
            logs: &[],
        },
        Case {
            text: "no graphics API comes up (vulkan: vulkan: Unable to find a Vulkan driver; opengl: no GL context (Gl: x))",
            env: windows(&[Vendor::Intel]),
            problem: Problem::NoVulkanDriver,
            args: &[],
            steps: &["step.driver_intel_windows"],
            logs: &[],
        },
        Case {
            text: "no graphics API comes up (opengl: no GL config fits the window)",
            env: windows(&[Vendor::Amd]),
            problem: Problem::NoOpenGl,
            args: &[],
            steps: &["step.driver_amd_windows"],
            logs: &[],
        },
    ] {
        check_case(&case);
    }
}

#[test]
fn linux_loading_errors() {
    for case in [
        Case {
            text: "/opt/melon/melon: error while loading shared libraries: libasound.so.2: cannot open shared object file: No such file or directory",
            env: ubuntu_amd(),
            problem: Problem::MissingLibrary,
            args: &["libasound.so.2"],
            steps: &["sudo apt install libasound2t64"],
            logs: &[],
        },
        Case {
            text: "error while loading shared libraries: libasound.so.2: cannot open shared object file",
            env: flatpak(),
            problem: Problem::MissingLibrary,
            args: &["libasound.so.2"],
            steps: &["step.flatpak_update"],
            logs: &[],
        },
        Case {
            text: "libfoo.so.3: cannot open shared object file: No such file or directory",
            env: Environment::unknown(),
            problem: Problem::MissingLibrary,
            args: &["libfoo.so.3"],
            steps: &["step.install_generic"],
            logs: &[],
        },
        Case {
            text: "Library libxkbcommon.so could not be loaded.",
            env: arch_nvidia("nvidia"),
            problem: Problem::MissingLibrary,
            args: &["libxkbcommon.so.0"],
            steps: &["sudo pacman -S libxkbcommon"],
            logs: &[],
        },
        Case {
            text: "os error at winit/src/platform_impl/linux/mod.rs:788: Failed to load one of xlib's shared libraries",
            env: ubuntu_amd(),
            problem: Problem::MissingLibrary,
            args: &["libX11, libXcursor, libXi, libXrandr"],
            steps: &["sudo apt install libx11-6 libxcursor1 libxi6 libxrandr2"],
            logs: &[],
        },
        Case {
            text: "./melon: /lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.39' not found (required by ./melon)",
            env: ubuntu_amd(),
            problem: Problem::SystemTooOld,
            args: &["glibc 2.39", "glibc 2.35"],
            steps: &["step.update_distro"],
            logs: &[],
        },
    ] {
        check_case(&case);
    }
}

#[test]
fn linux_display_errors() {
    let mut x11_only = ubuntu_amd();
    if let Some(session) = &mut x11_only.session {
        session.wayland_display = None;
    }
    for case in [
        Case {
            text: "os error at winit/src/platform_impl/linux/mod.rs:765: neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set.",
            env: flatpak(),
            problem: Problem::NoDisplay,
            args: &[],
            steps: &["org.example.Melon"],
            logs: &[],
        },
        Case {
            text: "Failed to open connection to X server",
            env: x11_only,
            problem: Problem::X11Unreachable,
            args: &[":0"],
            steps: &["step.xwayland", "step.no_sudo"],
            logs: &[],
        },
        Case {
            text: "Could not find wayland compositor",
            env: ubuntu_amd(),
            problem: Problem::WaylandUnreachable,
            args: &["wayland-0"],
            steps: &["step.no_sudo", "step.use_x11"],
            logs: &[],
        },
    ] {
        check_case(&case);
    }
}

#[test]
fn java_and_network_errors() {
    for (text, problem, args, steps) in [
        (
            "Exception in thread \"main\" java.lang.UnsupportedClassVersionError: net/minecraft/client/main/Main has been compiled by a more recent version of the Java Runtime (class file version 69.0), this version of the Java Runtime only recognizes class file versions up to 61.0",
            Problem::JavaTooOld,
            &["25", "17"][..],
            &["25"][..],
        ),
        (
            "Error occurred during initialization of VM\nCould not reserve enough space for 8388608KB object heap",
            Problem::JavaHeapReserve,
            &[],
            &["step.lower_java_memory"],
        ),
        (
            "java.lang.OutOfMemoryError: Java heap space",
            Problem::JavaOutOfMemory,
            &[],
            &["step.raise_java_memory"],
        ),
        (
            "Unrecognized option: --foo\nError: Could not create the Java Virtual Machine.",
            Problem::JavaBadArguments,
            &[],
            &["step.check_jvm_args"],
        ),
        (
            "No Java runtime: set one in the settings, or install Java.",
            Problem::JavaMissing,
            &[],
            &["step.install_java_any"],
        ),
        (
            "https://example.org/x: io: No such host is known. (os error 11001)",
            Problem::Offline,
            &[],
            &["step.check_connection"],
        ),
        ("host not found", Problem::Offline, &[], &["step.firewall"]),
        (
            "invalid peer certificate: UnknownIssuer",
            Problem::TlsIntercepted,
            &[],
            &["step.https_scanning"],
        ),
        (
            "invalid peer certificate: certificate expired: verification time 1 (UNIX), but certificate is not valid after 0 (1 seconds ago)",
            Problem::ClockWrong,
            &[],
            &["step.set_clock"],
        ),
        (
            "http 503",
            Problem::ServerError,
            &["503"],
            &["step.try_later"],
        ),
        (
            "C:\\x\\melon-launcher.exe: Operation did not complete successfully because the file contains a virus or potentially unwanted software. (os error 225)",
            Problem::Antivirus,
            &[],
            &["step.antivirus_report"],
        ),
        (
            "No space left on device (os error 28)",
            Problem::DiskFull,
            &[],
            &["step.free_disk"],
        ),
    ] {
        check_case(&Case {
            text,
            env: windows(&[Vendor::Nvidia]),
            problem,
            args,
            steps,
            logs: &[],
        });
    }
    assert_eq!(diagnose_text("http 404", &Environment::unknown()), None);
    assert_eq!(diagnose_text("all fine", &Environment::unknown()), None);
}

#[test]
fn game_output_reads_from_the_newest_line() {
    let lines = |lines: &[&str]| lines.iter().map(|&l| l.to_owned()).collect::<Vec<_>>();
    let env = ubuntu_amd();
    let panicked = lines(&[
        "[launcher] starting ~/melon",
        "[WARN] render: renderer: vulkan doesn't come up: Unable to find a Vulkan driver",
        "thread 'main' panicked at src/game/x.rs:1:2:",
        "index out of bounds",
    ]);
    let d = diagnose_output(&panicked, Exit::default(), &env).unwrap();
    assert_eq!(d.problem, Problem::Panic);
    let lost = lines(&[
        "[WARN] app::frame: Render error: the GPU lost the device (vulkan: The logical device has been lost.)",
        "[WARN] diagnose: diagnosis device_lost: The graphics driver stopped responding",
        "[WARN] diagnose:   try: Close other programs to free memory.",
    ]);
    let d = diagnose_output(
        &lost,
        Exit {
            code: Some(1),
            signal: None,
        },
        &env,
    )
    .unwrap();
    assert_eq!(d.problem, Problem::DeviceLost, "its own lines are left out");
    let network = lines(&["[WARN] net: connection refused"]);
    assert_eq!(
        diagnose_output(
            &network,
            Exit {
                code: Some(1),
                signal: None
            },
            &env
        ),
        None
    );
}

#[test]
fn exit_codes_and_signals() {
    let none = Vec::new();
    let windows = windows(&[Vendor::Nvidia]);
    let code = |code: u32| Exit {
        code: Some(miraculix::cast::Cast::wrapping_as::<i32>(code)),
        signal: None,
    };
    let signal = |signal: i32| Exit {
        code: None,
        signal: Some(signal),
    };
    let problem =
        |exit: Exit, env: &Environment| diagnose_output(&none, exit, env).map(|d| d.problem);
    assert_eq!(
        problem(code(0xC000_0135), &windows),
        Some(Problem::DllMissing)
    );
    assert_eq!(
        problem(code(0xC000_007B), &windows),
        Some(Problem::BadImage)
    );
    assert_eq!(
        problem(code(0xC000_001D), &windows),
        Some(Problem::CpuUnsupported)
    );
    assert_eq!(
        problem(code(0xC000_0005), &windows),
        Some(Problem::NativeCrash)
    );
    assert_eq!(problem(code(1), &windows), None);
    let linux = ubuntu_amd();
    assert_eq!(problem(signal(9), &linux), Some(Problem::Killed));
    assert_eq!(problem(signal(4), &linux), Some(Problem::CpuUnsupported));
    assert_eq!(problem(signal(11), &linux), Some(Problem::NativeCrash));
}

#[test]
fn texts_fill_in_and_translate() {
    let d = diagnose_text("libfoo.so.3: cannot open shared object file", &ubuntu_amd()).unwrap();
    let en = d.text(crate::i18n::languages::Language::EnUs);
    assert_eq!(
        en.what,
        "The game needs libfoo.so.3, which is not installed."
    );
    let de = d.text(crate::i18n::languages::Language::DeDe);
    assert!(de.what.contains("libfoo.so.3") && de.what != en.what);
    let log = diagnose_text(DEVICE_LOST, &windows(&[Vendor::Nvidia]))
        .unwrap()
        .to_string();
    assert!(log.starts_with("diagnosis device_lost: The graphics driver stopped responding"));
    assert!(log.contains("\n  try: ") && log.contains("\n  look: Event Viewer"));
    println!("{log}");
}

#[test]
fn a_software_renderer_is_worth_a_warning() {
    let mut env = windows(&[Vendor::Microsoft]);
    assert_eq!(check(&env), None);
    env.device = Some(device(
        DeviceKind::Software,
        "Microsoft Basic Render Driver",
        Vendor::Microsoft,
    ));
    let d = check(&env).unwrap();
    assert_eq!(d.problem, Problem::SoftwareRenderer);
    assert_eq!(d.args, ["Microsoft Basic Render Driver"]);
}
