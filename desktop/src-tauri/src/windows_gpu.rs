#[derive(Clone, Copy, Default)]
pub(crate) struct Acceleration {
    pub directml: bool,
    pub vulkan: bool,
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn meets_memory_requirements(dedicated_bytes: u64, peak_bytes_per_second: Option<u64>) -> bool {
    const MIN_VRAM: u64 = 4 * 1024 * 1024 * 1024;
    const MIN_BANDWIDTH: u64 = 128_000_000_000;
    dedicated_bytes >= MIN_VRAM && peak_bytes_per_second.is_some_and(|speed| speed >= MIN_BANDWIDTH)
}

#[cfg(any(all(windows, target_arch = "x86_64"), test))]
fn select_backends(adapters: &[bool]) -> Acceleration {
    let directml = adapters.first().copied().unwrap_or(false);
    // Vulkan device 0 need not be DXGI adapter 0. Only use it when the
    // worker cannot accidentally select a slower hardware adapter.
    Acceleration {
        directml,
        vulkan: directml && adapters.iter().all(|&fast| fast),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod probe {
    use super::{meets_memory_requirements, select_backends, Acceleration};
    use windows::Wdk::Graphics::Direct3D::{
        D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
        D3DKMT_ADAPTER_PERFDATACAPS, D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID,
        D3DKMT_QUERYADAPTERINFO, KMTQAITYPE_ADAPTERPERFDATA_CAPS,
    };
    use windows::Win32::Foundation::LUID;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE,
        DXGI_ERROR_NOT_FOUND,
    };

    fn peak_memory_bandwidth(luid: LUID) -> Option<u64> {
        let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            ..Default::default()
        };
        if unsafe { D3DKMTOpenAdapterFromLuid(&mut adapter) }.is_err() {
            return None;
        }
        // Query the static capabilities of physical adapter 0. Live bandwidth
        // counters reflect current traffic and can be near zero on an idle GPU.
        let mut caps = D3DKMT_ADAPTER_PERFDATACAPS::default();
        let mut query = D3DKMT_QUERYADAPTERINFO {
            hAdapter: adapter.hAdapter,
            Type: KMTQAITYPE_ADAPTERPERFDATA_CAPS,
            pPrivateDriverData: std::ptr::from_mut(&mut caps).cast(),
            PrivateDriverDataSize: std::mem::size_of_val(&caps) as u32,
        };
        let status = unsafe { D3DKMTQueryAdapterInfo(&mut query) };
        let _ = unsafe {
            D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER {
                hAdapter: adapter.hAdapter,
            })
        };
        status.is_ok().then_some(caps.MaxMemoryBandwidth)
    }

    pub(super) fn detect() -> windows::core::Result<Acceleration> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let mut adapters = Vec::new();
        for index in 0.. {
            let adapter = match unsafe { factory.EnumAdapters1(index) } {
                Ok(adapter) => adapter,
                Err(error) if error.code() == DXGI_ERROR_NOT_FOUND => break,
                Err(error) => return Err(error),
            };
            let desc = unsafe { adapter.GetDesc1()? };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                // Keep the position of adapter 0, the default for DirectML.
                if index == 0 {
                    adapters.push(false);
                }
                continue;
            }
            adapters.push(
                desc.Flags & DXGI_ADAPTER_FLAG_REMOTE.0 as u32 == 0
                    && meets_memory_requirements(
                        desc.DedicatedVideoMemory as u64,
                        peak_memory_bandwidth(desc.AdapterLuid),
                    ),
            );
        }
        Ok(select_backends(&adapters))
    }
}

pub(crate) fn available() -> Acceleration {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        static RESULT: std::sync::OnceLock<Acceleration> = std::sync::OnceLock::new();
        *RESULT.get_or_init(|| probe::detect().unwrap_or_default())
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    Acceleration::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_but_slow_or_unknown_memory_stays_on_cpu() {
        let eight_gib = 8_u64 << 30;
        for bandwidth in [None, Some(0), Some(64_000_000_000), Some(127_999_999_999)] {
            assert!(!meets_memory_requirements(eight_gib, bandwidth));
        }
        assert!(!meets_memory_requirements(
            (4_u64 << 30) - 1,
            Some(256_000_000_000)
        ));
        assert!(meets_memory_requirements(
            4_u64 << 30,
            Some(128_000_000_000)
        ));
    }

    #[test]
    fn each_worker_requires_a_suitable_target() {
        for (adapters, expected) in [
            (&[][..], (false, false)),
            (&[false][..], (false, false)),
            (&[true][..], (true, true)),
            (&[false, true][..], (false, false)),
            (&[true, false][..], (true, false)),
            (&[true, true][..], (true, true)),
        ] {
            let choice = select_backends(adapters);
            assert_eq!((choice.directml, choice.vulkan), expected);
        }
    }
}
