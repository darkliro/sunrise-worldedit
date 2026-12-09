//! Flag parsing helpers (`-a`, `-o`, combined flags, `-m <mask>`).

use crate::error::{Result, WorldEditError};
use crate::pattern::parse_mask;
use crate::types::PasteOptions;

use super::args::{AxisDirection, parse_direction, parse_i32};

pub(crate) fn parse_hv_amount(args: &[String], command: &str) -> Result<(bool, bool, i32)> {
    let usage = format!("{command} [-hv] <amount>");
    let mut horizontal = false;
    let mut vertical = false;
    let mut amount = None;
    for arg in args {
        let flag = arg.len() > 1
            && arg.starts_with('-')
            && arg[1..]
                .chars()
                .all(|ch| matches!(ch, 'h' | 'v' | 'H' | 'V'));
        if flag {
            for ch in arg[1..].chars() {
                match ch.to_ascii_lowercase() {
                    'h' => horizontal = true,
                    'v' => vertical = true,
                    _ => {}
                }
            }
        } else {
            if amount.is_some() {
                return Err(WorldEditError::Usage(usage));
            }
            let value = parse_i32(arg, &usage)?;
            if value < 0 {
                return Err(WorldEditError::Usage(usage));
            }
            amount = Some(value);
        }
    }
    let amount = amount.ok_or(WorldEditError::Usage(usage))?;
    Ok((horizontal, vertical, amount))
}

pub(crate) fn parse_stack_args(args: &[String]) -> Result<(bool, i32, AxisDirection)> {
    let usage = "//stack [-a] <count> [direction]";
    let mut ignore_air = false;
    let mut positional = Vec::new();
    for arg in args {
        if arg == "-a" {
            ignore_air = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else {
            positional.push(arg.as_str());
        }
    }
    if positional.is_empty() || positional.len() > 2 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let count = parse_i32(positional[0], usage)?;
    if count < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let direction = match positional.get(1) {
        Some(raw) => parse_direction(raw)?,
        None => AxisDirection::Up,
    };
    Ok((ignore_air, count, direction))
}

pub(crate) fn parse_move_args(
    args: &[String],
) -> Result<(bool, i32, AxisDirection, Option<crate::types::BlockPattern>)> {
    let usage = "//move [-a] <count> [direction] [leave-pattern]";
    let mut ignore_air = false;
    let mut positional = Vec::new();
    for arg in args {
        if arg == "-a" {
            ignore_air = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(WorldEditError::Usage(usage.to_owned()));
        } else {
            positional.push(arg.as_str());
        }
    }
    if positional.is_empty() || positional.len() > 3 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let count = parse_i32(positional[0], usage)?;
    if count < 1 {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    let mut index = 1;
    let mut direction = AxisDirection::Up;
    if let Some(raw) = positional.get(index)
        && let Some(parsed) = AxisDirection::parse(raw)
    {
        direction = parsed;
        index += 1;
    }
    let leave = match positional.get(index) {
        Some(raw) => Some(crate::pattern::parse_pattern(raw)?),
        None => None,
    };
    index += usize::from(leave.is_some());
    if index < positional.len() {
        return Err(WorldEditError::Usage(usage.to_owned()));
    }
    Ok((ignore_air, count, direction, leave))
}

#[derive(Default)]
pub(crate) struct CopyFlags {
    pub(crate) entities: bool,
    pub(crate) biomes: bool,
}

pub(crate) fn parse_copy_flags(args: &[String]) -> Result<CopyFlags> {
    let mut flags = CopyFlags::default();
    for arg in args {
        match arg.as_str() {
            "-e" => flags.entities = true,
            "-b" => flags.biomes = true,
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown //copy argument '{other}'"
                )));
            }
        }
    }
    Ok(flags)
}

pub(crate) struct PasteArgs {
    pub(crate) options: PasteOptions,
    pub(crate) entities: bool,
    pub(crate) biomes: bool,
}

pub(crate) fn parse_paste_args(args: &[String]) -> Result<PasteArgs> {
    let usage = "//paste [-a] [-o] [-s] [-n] [-v] [-m <mask>]";
    let mut options = PasteOptions {
        skip_structure_void: true,
        ..PasteOptions::default()
    };
    let mut entities = false;
    let mut biomes = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "-a" => options.ignore_air = true,
            "-o" => options.at_origin = true,
            "-s" => options.select_after = true,
            "-n" => options.preview = true,
            "-v" => options.skip_structure_void = false,
            "-e" => entities = true,
            "-b" => biomes = true,
            "-m" => {
                index += 1;
                let mask = args
                    .get(index)
                    .ok_or_else(|| WorldEditError::Usage(usage.to_owned()))?;
                options.source_mask = Some(parse_mask(mask)?);
            }
            other if other.starts_with("-m") && other.len() > 2 => {
                options.source_mask = Some(parse_mask(&other[2..])?);
            }
            other => {
                return Err(WorldEditError::Usage(format!(
                    "unknown //paste argument '{other}'; usage: {usage}"
                )));
            }
        }
        index += 1;
    }
    Ok(PasteArgs {
        options,
        entities,
        biomes,
    })
}
