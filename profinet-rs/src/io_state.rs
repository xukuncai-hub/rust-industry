//! Internal per-submodule state and IO data packing.

use crate::error::{Error, Result};
use crate::rt::{IoModule, IOPS_GOOD};

#[derive(Debug, Clone)]
pub(crate) struct ModuleState {
    pub module: IoModule,
    pub input: Vec<u8>,
    pub output: Vec<u8>,
    pub input_iops: u8,
    pub output_iops: u8,
    pub input_fresh: bool,
    pub output_fresh: bool,
}

impl ModuleState {
    pub fn new(module: IoModule) -> Self {
        Self {
            input: vec![0; usize::from(module.input_len)],
            output: vec![0; usize::from(module.output_len)],
            module,
            input_iops: IOPS_GOOD,
            output_iops: IOPS_GOOD,
            input_fresh: false,
            output_fresh: false,
        }
    }
}

pub(crate) fn find_index(modules: &[ModuleState], slot: u16, subslot: u16) -> Option<usize> {
    modules
        .iter()
        .position(|state| state.module.slot == slot && state.module.subslot == subslot)
}

/// Packs input or output data with one IOPS byte per non-empty submodule.
pub(crate) fn build_io_data(modules: &[ModuleState], inputs: bool) -> Vec<u8> {
    let mut data = Vec::new();
    for state in modules {
        let length = if inputs {
            state.module.input_len
        } else {
            state.module.output_len
        };
        if length == 0 {
            continue;
        }
        if inputs {
            data.extend_from_slice(&state.input);
            data.push(state.input_iops);
        } else {
            data.extend_from_slice(&state.output);
            data.push(state.output_iops);
        }
    }
    data
}

/// Parses input or output data and IOPS bytes into the module states.
pub(crate) fn apply_io_data(modules: &mut [ModuleState], data: &[u8], inputs: bool) -> Result<()> {
    let mut position = 0usize;
    for state in modules {
        let length = usize::from(if inputs {
            state.module.input_len
        } else {
            state.module.output_len
        });
        if length == 0 {
            continue;
        }
        if position + length + 1 > data.len() {
            return Err(Error::Rt(format!(
                "cyclic IO data truncated at slot {} subslot {}",
                state.module.slot, state.module.subslot
            )));
        }
        if inputs {
            state
                .input
                .copy_from_slice(&data[position..position + length]);
            state.input_iops = data[position + length];
            state.input_fresh = true;
        } else {
            state
                .output
                .copy_from_slice(&data[position..position + length]);
            state.output_iops = data[position + length];
            state.output_fresh = true;
        }
        position += length + 1;
    }
    if position != data.len() {
        return Err(Error::Rt(format!(
            "cyclic IO data has {} trailing bytes",
            data.len() - position
        )));
    }
    Ok(())
}
