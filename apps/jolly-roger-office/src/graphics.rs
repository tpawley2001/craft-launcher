//! Which graphics backends the start page's wgpu instance may initialize on Windows.
//!
//! eframe's default includes Vulkan, and enumerating Vulkan adapters can crash inside Intel's
//! `igvk64.dll` (an access violation in the driver, seen on an HD Graphics 530 with driver
//! 31.0.101.2111) before any Rust error handling runs, so the window never appears. Choosing an
//! adapter afterwards is too late: only leaving the backend out of the instance avoids it.
//! The apps do the same (GridCraft `graphics.rs`, storytold/gridcraft#120): DirectX 12 when it
//! has a usable hardware GPU, otherwise OpenGL, and Vulkan only when `WGPU_BACKEND` asks for it.

#![cfg_attr(not(windows), allow(dead_code))]

use eframe::wgpu::{Backends, DeviceType};

/// What the start-up probe learned about one DirectX 12 adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dx12Adapter {
    /// `Cpu` is WARP (Microsoft's software rasteriser).
    pub device_type: DeviceType,
    /// Whether the adapter offers the limits eframe will ask for.
    pub meets_limits: bool,
}

/// The backends to initialize on Windows: an explicit `backend_override` (`WGPU_BACKEND`) wins;
/// otherwise DirectX 12 alone when it has a usable hardware GPU, DirectX 12 + GL when DirectX 12
/// offers only WARP (virtual machines), and GL alone when DirectX 12 has nothing usable.
pub fn choose_backends(backend_override: Option<Backends>, dx12_adapters: &[Dx12Adapter]) -> Backends {
    if let Some(backends) = backend_override {
        return backends;
    }
    let hardware = |a: &&Dx12Adapter| a.device_type != DeviceType::Cpu;
    if dx12_adapters.iter().filter(hardware).any(|a| a.meets_limits) {
        Backends::DX12
    } else if !dx12_adapters.is_empty() && !dx12_adapters.iter().any(|a| hardware(&a)) {
        Backends::DX12 | Backends::GL
    } else {
        Backends::GL
    }
}

/// Restricts the instance eframe creates to the backends [`choose_backends`] picks, probing
/// DirectX 12 first with a short-lived instance of its own.
#[cfg(windows)]
pub fn configure(config: &mut eframe::WgpuConfiguration) {
    use eframe::egui_wgpu::WgpuSetup;
    use eframe::wgpu::{Dx12Compiler, Instance, InstanceDescriptor};

    let WgpuSetup::CreateNew(create) = &mut config.wgpu_setup else {
        return;
    };
    let backends = match Backends::from_env() {
        Some(backends) => {
            log::info!("graphics: WGPU_BACKEND override, backends {backends:?}");
            backends
        }
        None => {
            let mut adapters = Vec::new();
            // `Instance::new` panics when the build has no backend for the platform.
            if Instance::enabled_backend_features().contains(Backends::DX12) {
                let instance = Instance::new(InstanceDescriptor { backends: Backends::DX12, ..InstanceDescriptor::new_without_display_handle() });
                for adapter in pollster::block_on(instance.enumerate_adapters(Backends::DX12)) {
                    let info = adapter.get_info();
                    let required = (create.device_descriptor)(&adapter).required_limits;
                    let meets_limits = required.check_limits(&adapter.limits());
                    log::info!("graphics: DirectX 12 adapter {:?} ({:?}), limits ok: {meets_limits}", info.name, info.device_type);
                    adapters.push(Dx12Adapter { device_type: info.device_type, meets_limits });
                }
            }
            let backends = choose_backends(None, &adapters);
            log::info!("graphics: backends {backends:?}");
            backends
        }
    };
    // FXC (d3dcompiler_47.dll, part of Windows), never a stray dxcompiler.dll on the search path.
    create.instance_descriptor.backend_options.dx12.shader_compiler = Dx12Compiler::from_env().unwrap_or(Dx12Compiler::Fxc);
    create.instance_descriptor.backends = backends;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(meets_limits: bool) -> Dx12Adapter {
        Dx12Adapter { device_type: DeviceType::IntegratedGpu, meets_limits }
    }
    const WARP: Dx12Adapter = Dx12Adapter { device_type: DeviceType::Cpu, meets_limits: true };

    #[test]
    fn hardware_dx12_gpu_uses_dx12_only() {
        assert_eq!(choose_backends(None, &[gpu(true), WARP]), Backends::DX12);
    }

    #[test]
    fn vulkan_is_never_in_the_default() {
        for adapters in [vec![], vec![WARP], vec![gpu(false)], vec![gpu(true)]] {
            assert!(!choose_backends(None, &adapters).contains(Backends::VULKAN), "{adapters:?}");
        }
    }

    #[test]
    fn only_warp_keeps_dx12_next_to_gl() {
        assert_eq!(choose_backends(None, &[WARP]), Backends::DX12 | Backends::GL);
    }

    #[test]
    fn no_usable_dx12_gpu_uses_gl() {
        assert_eq!(choose_backends(None, &[]), Backends::GL);
        assert_eq!(choose_backends(None, &[gpu(false)]), Backends::GL);
    }

    #[test]
    fn wgpu_backend_override_wins() {
        assert_eq!(choose_backends(Some(Backends::VULKAN), &[gpu(true)]), Backends::VULKAN);
    }
}
