//! `XENIA_RENDER_GPU_TIMES=1`: how long the GPU spends on each kind of work.

use super::device::{Gpu, GpuResult};
use ash::vk;
use std::collections::BTreeMap;

const QUERIES: u32 = 8192;

/// One timestamp pool per frame. Every mark ends the section before it and names the next.
pub struct Timings {
    pools: Vec<vk::QueryPool>,
    labels: Vec<Vec<String>>,
    /// Nanoseconds and sections by label.
    totals: BTreeMap<String, (f64, u32)>,
    period: f64,
}

impl Timings {
    pub fn from_environment(gpu: &Gpu, frames: usize) -> GpuResult<Option<Self>> {
        if std::env::var_os("XENIA_RENDER_GPU_TIMES").is_none() {
            return Ok(None);
        }
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::TIMESTAMP)
            .query_count(QUERIES);
        let pools = (0..frames)
            // SAFETY: plain creation; `destroy` frees the pools.
            .map(|_| unsafe { gpu.device.create_query_pool(&info, None) })
            .collect::<GpuResult<Vec<_>>>()?;
        Ok(Some(Self {
            pools,
            labels: vec![Vec::new(); frames],
            totals: BTreeMap::new(),
            period: f64::from(gpu.timestamp_period),
        }))
    }

    /// Takes the times of a finished frame and readies it for recording into `commands`.
    pub fn begin(&mut self, gpu: &Gpu, frame: usize, commands: vk::CommandBuffer) {
        let labels = std::mem::take(&mut self.labels[frame]);
        let mut stamps = vec![0_u64; labels.len()];
        // SAFETY: the frame's fence was waited for, and that many queries were written.
        unsafe {
            if !stamps.is_empty()
                && gpu
                    .device
                    .get_query_pool_results(
                        self.pools[frame],
                        0,
                        &mut stamps,
                        vk::QueryResultFlags::TYPE_64,
                    )
                    .is_ok()
            {
                for (label, pair) in labels.into_iter().zip(stamps.windows(2)) {
                    let total = self.totals.entry(label).or_default();
                    total.0 += pair[1].saturating_sub(pair[0]) as f64 * self.period;
                    total.1 += 1;
                }
            }
            gpu.device
                .cmd_reset_query_pool(commands, self.pools[frame], 0, QUERIES);
        }
    }

    pub fn mark(&mut self, gpu: &Gpu, frame: usize, commands: vk::CommandBuffer, label: String) {
        let labels = &mut self.labels[frame];
        if labels.len() as u32 == QUERIES {
            return;
        }
        // SAFETY: recording command buffer; the query was reset at the frame's start.
        unsafe {
            gpu.device.cmd_write_timestamp(
                commands,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                self.pools[frame],
                labels.len() as u32,
            );
        }
        labels.push(label);
    }

    /// Prints and forgets the averages over `swaps` guest frames, the costliest first.
    pub fn print(&mut self, swaps: u32) {
        let mut totals: Vec<_> = std::mem::take(&mut self.totals).into_iter().collect();
        totals.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        let per_swap = 1e-6 / f64::from(swaps);
        let sum: f64 = totals.iter().map(|(_, (time, _))| time * per_swap).sum();
        eprintln!("renderer: GPU {sum:.2} ms per frame");
        for (label, (time, count)) in totals.iter().take(30) {
            eprintln!(
                "renderer:   {:6.2} ms {:6.1}x {label}",
                time * per_swap,
                f64::from(*count) / f64::from(swaps)
            );
        }
    }

    pub fn destroy(&self, gpu: &Gpu) {
        for pool in &self.pools {
            // SAFETY: called once, with the device idle.
            unsafe { gpu.device.destroy_query_pool(*pool, None) };
        }
    }
}
