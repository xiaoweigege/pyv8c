// Offline waveform generator using Chromium's packed real inverse FFT layout.
// The packing algorithm follows rustfft_ffi.rs, Copyright 2026 The Chromium
// Authors, under the BSD 3-Clause license in third_party_licenses/CHROMIUM-LICENSE.txt.
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use rustfft::{FftPlanner, num_complex::Complex};
use std::sync::OnceLock;
mod compressor;

const SIZE: usize = 4096;
const HALF: usize = SIZE / 2;

fn waveform_table(kind: usize, limit: usize) -> Vec<f32> {
    let mut imag = vec![0.0f32; HALF];
    for n in 1..=limit.min(HALF - 1) {
        let p = 2.0f32 / ((n as f32) * std::f32::consts::PI);
        let b = match kind {
            0 => {
                if n == 1 {
                    1.0
                } else {
                    0.0
                }
            }
            1 => {
                if n % 2 != 0 {
                    2.0 * p
                } else {
                    0.0
                }
            }
            2 => {
                if n % 2 != 0 {
                    p
                } else {
                    -p
                }
            }
            3 => {
                if n % 2 != 0 {
                    2.0 * (p * p) * if ((n - 1) / 2) % 2 == 0 { 1.0 } else { -1.0 }
                } else {
                    0.0
                }
            }
            _ => unreachable!(),
        };
        imag[n] = -b * SIZE as f32;
    }
    let mut z = vec![Complex::<f32>::new(0.0, 0.0); HALF];
    for k in 1..=(HALF - 1) / 2 {
        let x = Complex::new(0.0f32, imag[k]);
        let y = Complex::new(0.0f32, -imag[HALF - k]);
        let even = (x + y) * 0.5f32;
        let theta = -2.0 * std::f64::consts::PI * k as f64 / SIZE as f64;
        let twiddle = Complex::new((0.5 * theta.cos()) as f32, (0.5 * theta.sin()) as f32);
        let odd = twiddle.conj() * (x - y);
        let iodd = Complex::new(-odd.im, odd.re);
        z[k] = even + iodd;
        z[HALF - k] = (even - iodd).conj();
    }
    z[HALF / 2] = Complex::new(0.0, -imag[HALF / 2]);
    FftPlanner::<f32>::new()
        .plan_fft_inverse(HALF)
        .process(&mut z);
    let mut out = Vec::with_capacity(SIZE);
    for value in z {
        out.push(value.re / HALF as f32);
        out.push(value.im / HALF as f32);
    }
    out
}

fn generate_wave_tables() -> Vec<u8> {
    let mut out = Vec::with_capacity(4 * 36 * SIZE * 4);
    for kind in 0..4 {
        let full = waveform_table(kind, HALF - 1);
        let peak = full.iter().fold(0.0f32, |a, &x| a.max(x.abs()));
        let scale = 1.0f32 / peak;
        for index in 0..36 {
            let exponent = -(index as f32 * 400.0f32) / 1200.0f32;
            let limit = ((2.0f64.powf(exponent as f64) as f32) * HALF as f32) as usize;
            for x in waveform_table(kind, limit) {
                out.extend_from_slice(&(x * scale).to_le_bytes());
            }
        }
    }
    out
}

static WAVE_TABLES: OnceLock<Vec<u8>> = OnceLock::new();

fn table_sample(tables: &[u8], kind: usize, band: usize, index: usize) -> f32 {
    let pos = ((kind * 36 + band) * SIZE + (index & (SIZE - 1))) * 4;
    f32::from_le_bytes(tables[pos..pos + 4].try_into().unwrap())
}

// ProcessKRateVector's interpolation: x0 + f * (x1 - x0), all in float32.
fn wave_sample_vector(kind: usize, position: f64, high: usize, low: usize, mix: f32) -> f32 {
    let tables = WAVE_TABLES.get_or_init(generate_wave_tables);
    let index = position as usize;
    let following = (index + 1) % SIZE;
    let fraction = position as f32 - index as f32;
    let sample = |band: usize| {
        let first = table_sample(tables, kind, band, index);
        first + fraction * (table_sample(tables, kind, band, following) - first)
    };
    let upper = sample(high);
    upper + mix * (sample(low) - upper)
}

// DoInterpolation's scalar path (linear, 3-point, or 5-point), accumulating in
// double precision and applying Blink's two table weights before narrowing.
fn wave_sample_scalar(
    kind: usize,
    position: f64,
    high: usize,
    low: usize,
    mix: f32,
    increment: f32,
) -> f32 {
    let tables = WAVE_TABLES.get_or_init(generate_wave_tables);
    let read_index_0 = position as u32;
    let mask = SIZE - 1;
    let table = |band: usize, index: usize| {
        f64::from(table_sample(tables, kind, band, index & mask))
    };
    if increment >= 0.3 {
        return wave_sample_vector(kind, position, high, low, mix);
    }
    let incr = increment.abs();
    let (sample_higher, sample_lower) = if incr >= 0.3 {
        let fraction = (position as f32 - (read_index_0 as f32)) as f64;
        let i0 = read_index_0 as usize;
        let i1 = i0 + 1;
        let higher = (1.0 - fraction) * table(high, i0) + fraction * table(high, i1);
        let lower = (1.0 - fraction) * table(low, i0) + fraction * table(low, i1);
        (higher, lower)
    } else if incr >= 0.16 {
        let t = position - f64::from(read_index_0);
        let a = [0.5 * t * (t - 1.0), 1.0 - t * t, 0.5 * t * (t + 1.0)];
        let mut higher = 0.0;
        let mut lower = 0.0;
        for (k, weight) in a.iter().enumerate() {
            let index = (read_index_0 as usize).wrapping_add(k).wrapping_sub(1);
            higher += weight * table(high, index);
            lower += weight * table(low, index);
        }
        (higher, lower)
    } else {
        let t = position - f64::from(read_index_0);
        let t2 = t * t;
        let a = [
            t * (t2 - 1.0) * (t - 2.0) / 24.0,
            -t * (t - 1.0) * (t2 - 4.0) / 6.0,
            (t2 - 1.0) * (t2 - 4.0) / 4.0,
            -t * (t + 1.0) * (t2 - 4.0) / 6.0,
            t * (t2 - 1.0) * (t + 2.0) / 24.0,
        ];
        let mut higher = 0.0;
        let mut lower = 0.0;
        for (k, weight) in a.iter().enumerate() {
            let index = (read_index_0 as usize).wrapping_add(k).wrapping_sub(2);
            higher += weight * table(high, index);
            lower += weight * table(low, index);
        }
        (higher, lower)
    };
    let one_minus = 1.0f32 - mix;
    (f64::from(one_minus) * sample_higher + f64::from(mix) * sample_lower) as f32
}

fn bands_for(frequency: f32, rate: f32, vector: bool) -> (u32, u32, f32) {
    let lowest = rate / SIZE as f32;
    let pitch = if cfg!(target_arch = "aarch64") && vector {
        // The NEON four-lane overload multiplies by reciprocals instead of
        // dividing; its pitch range is computed the same in float.
        let ratio = if frequency > 0.0 {
            frequency.abs() * (1.0f32 / lowest)
        } else {
            0.5f32
        };
        let cents = ratio.log2() * 1200.0f32;
        (1.0f32 + cents * (1.0f32 / 400.0f32)).clamp(0.0, 35.0)
    } else {
        let ratio = if frequency > 0.0 {
            frequency.abs() / lowest
        } else {
            0.5f32
        };
        let cents = ratio.log2() * 1200.0f32;
        (1.0f32 + cents / 400.0f32).clamp(0.0, 35.0)
    };
    let high = pitch as u32;
    let low = (high + 1).min(35);
    let mix = pitch - high as f32;
    (high, low, mix)
}

#[pyfunction]
#[pyo3(signature = (frequency, rate, vector=false))]
fn oscillator_bands(frequency: f32, rate: f32, vector: bool) -> PyResult<(u32, u32, f32)> {
    use pyo3::exceptions::PyValueError;
    if !frequency.is_finite() || !rate.is_finite() || rate <= 0.0 {
        return Err(PyValueError::new_err("invalid oscillator band parameters"));
    }
    Ok(bands_for(frequency, rate, vector))
}

#[derive(Default)]
struct OscillatorState {
    phase: f64,
    lanes: Option<[f32; 4]>,
    lane: usize,
    increment: Option<f32>,
}

// WrapVirtualIndexVector, shared by the SSE2 and NEON kernels.
fn wrap_lane(x: f32) -> f32 {
    let inverse = 1.0f32 / SIZE as f32;
    let r = x * inverse;
    let mut f = r.trunc() as i32;
    if r < f as f32 {
        f -= 1;
    }
    x - (f as f32) * SIZE as f32
}

fn initial_lane(virtual_index: f64, increment: f32, lane: usize) -> f32 {
    let offset = lane as f32 * increment;
    if cfg!(target_arch = "aarch64") {
        (virtual_index as f32) + offset
    } else {
        (virtual_index + f64::from(offset)) as f32
    }
}

impl OscillatorState {
    fn step(&mut self, frame: usize, increment: f32, vector: bool) -> f64 {
        let read_phase = if vector {
            if frame % 128 == 0 || self.lanes.is_none() || self.increment != Some(increment) {
                let virtual_index = self.phase * SIZE as f64;
                let mut lanes = [0.0; 4];
                for (lane, value) in lanes.iter_mut().enumerate() {
                    *value = wrap_lane(initial_lane(virtual_index, increment, lane));
                }
                self.lanes = Some(lanes);
                self.increment = Some(increment);
                self.lane = 0;
            }
            let lanes = self.lanes.as_mut().unwrap();
            let position = lanes[self.lane];
            lanes[self.lane] = wrap_lane(position + 4.0f32 * increment);
            self.lane = (self.lane + 1) % 4;
            position as f64 / SIZE as f64
        } else {
            self.lanes = None;
            self.phase
        };
        self.phase = (self.phase + increment as f64 / SIZE as f64).rem_euclid(1.0);
        read_phase
    }
}

#[pyfunction]
fn oscillator_phase_step(
    phase: f64,
    lanes: Option<[f32; 4]>,
    lane: usize,
    previous_increment: Option<f32>,
    increment: f32,
    frame: usize,
    vector: bool,
) -> PyResult<(f64, f64, Option<[f32; 4]>, usize, Option<f32>)> {
    if lane >= 4 || !phase.is_finite() || !increment.is_finite() {
        return Err(pyo3::exceptions::PyValueError::new_err(
            "invalid oscillator state",
        ));
    }
    let mut state = OscillatorState {
        phase,
        lanes,
        lane,
        increment: previous_increment,
    };
    let read_phase = state.step(frame, increment, vector);
    Ok((
        read_phase,
        state.phase,
        state.lanes,
        state.lane,
        state.increment,
    ))
}

#[pyfunction]
#[pyo3(signature = (kind, phase, high, low, mix, scalar=false, increment=0.0))]
fn oscillator_waveform(
    kind: usize,
    phase: f64,
    high: usize,
    low: usize,
    mix: f32,
    scalar: bool,
    increment: f32,
) -> PyResult<f32> {
    if kind >= 4 || high >= 36 || low >= 36 || !(0.0..1.0).contains(&phase) {
        return Err(pyo3::exceptions::PyValueError::new_err(
            "invalid waveform parameters",
        ));
    }
    if scalar {
        Ok(wave_sample_scalar(
            kind,
            phase * SIZE as f64,
            high,
            low,
            mix,
            increment,
        ))
    } else {
        Ok(wave_sample_vector(
            kind,
            phase * SIZE as f64,
            high,
            low,
            mix,
        ))
    }
}

/// Render a constant oscillator with the same state and interpolation code.
#[pyfunction]
#[pyo3(signature = (kind, count, increment, high, low, mix, arate_bands=None, vector_from_start=false))]
fn oscillator_block<'py>(
    py: Python<'py>,
    kind: usize,
    count: usize,
    increment: f32,
    high: usize,
    low: usize,
    mix: f32,
    arate_bands: Option<(u32, u32, f32)>,
    vector_from_start: bool,
) -> PyResult<(Bound<'py, PyBytes>, f64, Option<Vec<f32>>, usize)> {
    use pyo3::exceptions::PyValueError;
    if kind >= 4 || high >= 36 || low >= 36 || !increment.is_finite() || increment <= 0.0 {
        return Err(PyValueError::new_err("invalid oscillator parameters"));
    }
    if let Some((start_high, start_low, start_mix)) = arate_bands {
        if start_high >= 36 || start_low >= 36 || !start_mix.is_finite() {
            return Err(PyValueError::new_err("invalid oscillator parameters"));
        }
    }
    let render = || {
        let mut out = Vec::with_capacity(count.saturating_mul(4));
        let mut state = OscillatorState::default();
        for frame in 0..count {
            let vector = increment >= 0.3 && (vector_from_start || frame >= 128);
            let phase = state.step(frame, increment, vector);
            let position = phase * SIZE as f64;
            let sample = if let Some((start_high, start_low, start_mix)) = arate_bands {
                if frame < 128 {
                    if increment >= 0.3 {
                        wave_sample_vector(kind, position, start_high as usize,
                                           start_low as usize, start_mix)
                    } else {
                        wave_sample_scalar(kind, position, start_high as usize,
                                           start_low as usize, start_mix, increment)
                    }
                } else if increment >= 0.3 {
                    wave_sample_vector(kind, position, high, low, mix)
                } else {
                    wave_sample_scalar(kind, position, high, low, mix, increment)
                }
            } else if vector {
                wave_sample_vector(kind, position, high, low, mix)
            } else {
                wave_sample_scalar(kind, position, high, low, mix, increment)
            };
            out.extend_from_slice(&sample.to_le_bytes());
        }
        (out, state)
    };
    let (out, state) = if count >= 4096 {
        py.detach(render)
    } else {
        render()
    };
    Ok((
        PyBytes::new(py, &out),
        state.phase,
        state.lanes.map(|lanes| lanes.to_vec()),
        state.lane,
    ))
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<compressor::CompressorDSP>()?;
    m.add_function(wrap_pyfunction!(oscillator_bands, m)?)?;
    m.add_function(wrap_pyfunction!(oscillator_phase_step, m)?)?;
    m.add_function(wrap_pyfunction!(oscillator_waveform, m)?)?;
    m.add_function(wrap_pyfunction!(oscillator_block, m)?)?;
    Ok(())
}
