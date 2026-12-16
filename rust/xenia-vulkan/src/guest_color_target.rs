//! Guest color-surface validation and proof-based linear RGBA8 resolve staging.
//! EDRAM/tiled layouts remain explicitly unsupported. A staged write list is
//! not committed to guest memory and never retires a PM4 draw or guest fence.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestColorLayout {
    /// Physical guest bytes are R, G, B, A.
    LinearRgba8,
    /// XSDK COPY_DEST_SWAP output is A, R, G, B in big-endian guest memory.
    LinearArgb8,
    EdRamTiled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestColorSurface {
    pub physical_base: u32,
    pub width: u32,
    pub height: u32,
    pub pitch_bytes: u32,
    pub layout: GuestColorLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelSample {
    pub x: u32,
    pub y: u32,
    pub rgba: [u8; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestColorWrite {
    pub physical_address: u32,
    /// Guest CPU-visible big-endian dword, as required by PM4 memory callbacks.
    pub value: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedGuestColorResolve {
    pub surface: GuestColorSurface,
    pub writes: Vec<GuestColorWrite>,
    pub verified_samples: [PixelSample; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestColorResolveError {
    UnsupportedEdRamLayout,
    InvalidExtent,
    InvalidPitch,
    UnalignedBase,
    AddressOutOfRange,
    ReadbackLengthMismatch,
    InvalidPixelSample,
    DuplicateSamplePosition,
    IdenticalSampleColors,
    PixelMismatch,
}

/// Validate dimensions, pitch, and the guest physical aperture before any
/// Vulkan allocation, guest memory access, or writeback can take place.
pub fn validate_guest_color_surface(
    surface: GuestColorSurface,
) -> Result<usize, GuestColorResolveError> {
    if !matches!(
        surface.layout,
        GuestColorLayout::LinearRgba8 | GuestColorLayout::LinearArgb8
    ) {
        return Err(GuestColorResolveError::UnsupportedEdRamLayout);
    }
    if surface.width == 0 || surface.height == 0 {
        return Err(GuestColorResolveError::InvalidExtent);
    }
    let width_bytes = surface
        .width
        .checked_mul(4)
        .ok_or(GuestColorResolveError::InvalidExtent)?;
    if surface.pitch_bytes < width_bytes || surface.pitch_bytes % 4 != 0 {
        return Err(GuestColorResolveError::InvalidPitch);
    }
    if surface.physical_base % 4 != 0 {
        return Err(GuestColorResolveError::UnalignedBase);
    }
    // The last visible pixel's last byte must fit within the 512 MiB physical
    // aperture; padding after the final row does not require backing memory.
    let end = u64::from(surface.physical_base)
        + u64::from(surface.height - 1) * u64::from(surface.pitch_bytes)
        + u64::from(width_bytes);
    if end > 0x2000_0000 {
        return Err(GuestColorResolveError::AddressOutOfRange);
    }
    usize::try_from(u64::from(surface.width) * u64::from(surface.height) * 4)
        .map_err(|_| GuestColorResolveError::InvalidExtent)
}

/// Independently verify two different pixels (foreground/background) on
/// actual readback bytes before constructing any guest-memory write plan.
pub fn stage_guest_color_resolve(
    surface: GuestColorSurface,
    rgba8: &[u8],
    samples: [PixelSample; 2],
) -> Result<StagedGuestColorResolve, GuestColorResolveError> {
    let byte_count = validate_guest_color_surface(surface)?;
    if rgba8.len() != byte_count {
        return Err(GuestColorResolveError::ReadbackLengthMismatch);
    }
    if samples[0].x == samples[1].x && samples[0].y == samples[1].y {
        return Err(GuestColorResolveError::DuplicateSamplePosition);
    }
    if samples[0].rgba == samples[1].rgba {
        return Err(GuestColorResolveError::IdenticalSampleColors);
    }
    for sample in samples {
        if sample.x >= surface.width || sample.y >= surface.height {
            return Err(GuestColorResolveError::InvalidPixelSample);
        }
        let index = (sample.y as usize * surface.width as usize + sample.x as usize) * 4;
        if rgba8[index..index + 4] != sample.rgba {
            return Err(GuestColorResolveError::PixelMismatch);
        }
    }

    // Build the complete write vector off to the side. Returning it never
    // invokes write_physical and cannot mutate guest memory or guest fences.
    let mut writes = Vec::with_capacity(byte_count / 4);
    for y in 0..surface.height {
        for x in 0..surface.width {
            let index = (y as usize * surface.width as usize + x as usize) * 4;
            let rgba: [u8; 4] = rgba8[index..index + 4]
                .try_into()
                .expect("four RGBA8 bytes");
            let memory_bytes = match surface.layout {
                GuestColorLayout::LinearRgba8 => rgba,
                GuestColorLayout::LinearArgb8 => [rgba[3], rgba[0], rgba[1], rgba[2]],
                GuestColorLayout::EdRamTiled => unreachable!("layout validated above"),
            };
            let value = u32::from_be_bytes(memory_bytes);
            let address = u64::from(surface.physical_base)
                + u64::from(y) * u64::from(surface.pitch_bytes)
                + u64::from(x) * 4;
            writes.push(GuestColorWrite {
                physical_address: u32::try_from(address).expect("surface bounds validated"),
                value,
            });
        }
    }
    Ok(StagedGuestColorResolve {
        surface,
        writes,
        verified_samples: samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn surface() -> GuestColorSurface {
        GuestColorSurface {
            physical_base: 0x1000,
            width: 2,
            height: 2,
            pitch_bytes: 16,
            layout: GuestColorLayout::LinearRgba8,
        }
    }

    fn rgba() -> [u8; 16] {
        [
            0, 0, 0, 255, 255, 255, 255, 255, 10, 20, 30, 255, 50, 60, 70, 255,
        ]
    }

    fn samples() -> [PixelSample; 2] {
        [
            PixelSample {
                x: 0,
                y: 0,
                rgba: [0, 0, 0, 255],
            },
            PixelSample {
                x: 1,
                y: 0,
                rgba: [255, 255, 255, 255],
            },
        ]
    }

    #[test]
    fn valid_linear_surface_preserves_pitch_endian_and_sample_evidence() {
        let plan = stage_guest_color_resolve(surface(), &rgba(), samples()).unwrap();
        assert_eq!(plan.writes.len(), 4);
        assert_eq!(
            plan.writes[0],
            GuestColorWrite {
                physical_address: 0x1000,
                value: 0x0000_00ff
            }
        );
        assert_eq!(
            plan.writes[1],
            GuestColorWrite {
                physical_address: 0x1004,
                value: 0xffff_ffff
            }
        );
        assert_eq!(
            plan.writes[2],
            GuestColorWrite {
                physical_address: 0x1010,
                value: 0x0a14_1eff
            }
        );
        assert_eq!(plan.writes[3].physical_address, 0x1014);
    }

    #[test]
    fn xdk_copy_swap_stages_argb_guest_memory_bytes() {
        let surface = GuestColorSurface {
            layout: GuestColorLayout::LinearArgb8,
            ..surface()
        };
        let plan = stage_guest_color_resolve(surface, &rgba(), samples()).unwrap();
        assert_eq!(plan.writes[0].value, 0xff00_0000);
        assert_eq!(plan.writes[1].value, 0xffff_ffff);
        assert_eq!(plan.writes[2].value, 0xff0a_141e);
    }

    #[test]
    fn rejects_unimplemented_edram_invalid_pitch_aperture_and_overflow() {
        assert_eq!(
            validate_guest_color_surface(GuestColorSurface {
                layout: GuestColorLayout::EdRamTiled,
                ..surface()
            }),
            Err(GuestColorResolveError::UnsupportedEdRamLayout)
        );
        assert_eq!(
            validate_guest_color_surface(GuestColorSurface {
                pitch_bytes: 4,
                ..surface()
            }),
            Err(GuestColorResolveError::InvalidPitch)
        );
        assert_eq!(
            validate_guest_color_surface(GuestColorSurface {
                physical_base: 0x1001,
                ..surface()
            }),
            Err(GuestColorResolveError::UnalignedBase)
        );
        assert_eq!(
            validate_guest_color_surface(GuestColorSurface {
                physical_base: 0x1fff_fff0,
                ..surface()
            }),
            Err(GuestColorResolveError::AddressOutOfRange)
        );
        assert_eq!(
            validate_guest_color_surface(GuestColorSurface {
                width: u32::MAX,
                ..surface()
            }),
            Err(GuestColorResolveError::InvalidExtent)
        );
        assert_eq!(
            validate_guest_color_surface(GuestColorSurface {
                height: 0,
                ..surface()
            }),
            Err(GuestColorResolveError::InvalidExtent)
        );
    }

    #[test]
    fn rejects_false_or_ambiguous_pixel_evidence_without_write_plan() {
        let good = rgba();
        let mut wrong = samples();
        wrong[1].rgba[0] = 0;
        assert_eq!(
            stage_guest_color_resolve(surface(), &good, wrong),
            Err(GuestColorResolveError::PixelMismatch)
        );
        let mut duplicate = samples();
        duplicate[1].x = 0;
        assert_eq!(
            stage_guest_color_resolve(surface(), &good, duplicate),
            Err(GuestColorResolveError::DuplicateSamplePosition)
        );
        let mut same = samples();
        same[1].rgba = same[0].rgba;
        assert_eq!(
            stage_guest_color_resolve(surface(), &good, same),
            Err(GuestColorResolveError::IdenticalSampleColors)
        );
        assert_eq!(
            stage_guest_color_resolve(surface(), &good[0..12], samples()),
            Err(GuestColorResolveError::ReadbackLengthMismatch)
        );
        let mut invalid = samples();
        invalid[1].y = 2;
        assert_eq!(
            stage_guest_color_resolve(surface(), &good, invalid),
            Err(GuestColorResolveError::InvalidPixelSample)
        );
    }
}
