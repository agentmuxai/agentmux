// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Linux-only GPU capability probing — drives ANGLE backend selection
// in `on_before_command_line_processing` (see the parent `app` module's
// `wrap_app!` block). Split out of the single-file `app` module (now `app/mod.rs`).

/// GPU capability tier, measured once at startup to drive ANGLE backend
/// selection. Precedence: hardware Vulkan → hardware GL → software (SwiftShader).
/// ANGLE is only retargeted, never bypassed. See the GPU block in
/// `on_before_command_line_processing` and
/// docs/specs/SPEC_LINUX_GPU_BACKEND_PRECEDENCE_2026_06_13.md.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum GpuTier {
    /// A hardware Vulkan device is present — leave Chromium's default (Vulkan).
    HwVulkan,
    /// No hardware Vulkan but a DRM render node exists — route ANGLE to GL and
    /// override the GPU blocklist (the VMware/SVGA3D case).
    HwGl,
    /// Neither — leave Chromium's default (software SwiftShader).
    Software,
}

#[cfg(target_os = "linux")]
impl GpuTier {
    fn as_str(self) -> &'static str {
        match self {
            GpuTier::HwVulkan => "hw-vulkan",
            GpuTier::HwGl => "hw-gl",
            GpuTier::Software => "software",
        }
    }
    fn from_str(s: &str) -> Option<Self> {
        match s {
            "hw-vulkan" => Some(GpuTier::HwVulkan),
            "hw-gl" => Some(GpuTier::HwGl),
            "software" => Some(GpuTier::Software),
            _ => None,
        }
    }
}

/// Resolve the GPU tier once. `on_before_command_line_processing` runs per
/// process; the browser process (which starts first, before any child is
/// spawned) finds `AGENTMUX_GPU_TIER` unset, probes the hardware, and publishes
/// the result. Child processes (gpu/renderer/utility) inherit that env var and
/// read it back — so the `VkInstance` probe runs exactly once, in the browser.
#[cfg(target_os = "linux")]
pub(crate) fn detect_gpu_tier() -> GpuTier {
    if let Ok(v) = std::env::var("AGENTMUX_GPU_TIER") {
        if let Some(t) = GpuTier::from_str(&v) {
            return t;
        }
    }
    let tier = if has_hardware_vulkan() {
        GpuTier::HwVulkan
    } else if has_drm_render_node() {
        gl_tier(super::gl_probe::hardware_gl_renderer(), std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty()))
    } else {
        GpuTier::Software
    };
    // Publish for child processes (inherited through the environment on spawn).
    std::env::set_var("AGENTMUX_GPU_TIER", tier.as_str());
    tracing::info!(tier = tier.as_str(), "resolved GPU tier for ANGLE selection");
    tier
}

/// The tier for a machine with a render node and no hardware Vulkan, from the GL probe's hardware renderer (`None`: no
/// hardware GL). A virtual GPU that cannot scan out under Wayland starts in software on a Wayland session, so the
/// window process does not crash on its first start; `AGENTMUX_GPU_TIER=hw-gl` still forces the hardware path.
#[cfg(target_os = "linux")]
fn gl_tier(renderer: Option<String>, wayland_session: bool) -> GpuTier {
    match renderer {
        Some(r) if wayland_session && super::gl_probe::fails_under_wayland(&r) => {
            tracing::info!(renderer = r, "this virtual GPU cannot scan out under Wayland; using the software tier");
            GpuTier::Software
        }
        Some(_) => GpuTier::HwGl,
        None => GpuTier::Software,
    }
}

/// True if a *hardware* Vulkan device is present. Enumerates Vulkan physical
/// devices and accepts any whose `device_type` is not `CPU` — llvmpipe/lavapipe/
/// SwiftShader all report `CPU`. Fully defensive: any load/create/enumerate
/// failure ⇒ false (we then fall through to the GL check).
#[cfg(target_os = "linux")]
fn has_hardware_vulkan() -> bool {
    use ash::vk;
    let entry = match unsafe { ash::Entry::load() } {
        Ok(e) => e,
        Err(_) => return false,
    };
    let app_info = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_0);
    let create_info = vk::InstanceCreateInfo::default().application_info(&app_info);
    let instance = match unsafe { entry.create_instance(&create_info, None) } {
        Ok(i) => i,
        Err(_) => return false,
    };
    let has_hw = unsafe { instance.enumerate_physical_devices() }
        .map(|devices| {
            devices.iter().any(|&d| {
                unsafe { instance.get_physical_device_properties(d) }.device_type
                    != vk::PhysicalDeviceType::CPU
            })
        })
        .unwrap_or(false);
    unsafe { instance.destroy_instance(None) };
    has_hw
}

/// True if a DRM render node (`/dev/dri/renderD*`) exists: a kernel GPU driver
/// is present. Necessary but NOT sufficient for hardware GL. VMware's vmwgfx
/// exposes a render node even with "Accelerate 3D graphics" off, where no
/// hardware GL exists (charlie, 2026-09-29). [`hardware_gl_confirmed`] is what
/// decides.
#[cfg(target_os = "linux")]
fn has_drm_render_node() -> bool {
    std::fs::read_dir("/dev/dri")
        .map(|rd| {
            rd.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("renderD"))
        })
        .unwrap_or(false)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{gl_tier, GpuTier};

    const SVGA: &str = "SVGA3D; build: RELEASE;  LLVM;";

    #[test]
    fn a_virtual_gpu_starts_in_software_on_a_wayland_session_only() {
        assert!(gl_tier(Some(SVGA.into()), true) == GpuTier::Software);
        assert!(gl_tier(Some(SVGA.into()), false) == GpuTier::HwGl, "an X11 session keeps the hardware path");
    }

    #[test]
    fn other_gpus_and_no_hardware_gl_are_unchanged() {
        assert!(gl_tier(Some("Mesa Intel(R) UHD Graphics 630 (CFL GT2)".into()), true) == GpuTier::HwGl);
        assert!(gl_tier(None, true) == GpuTier::Software);
    }
}
