use std::path::PathBuf;

use crate::{
    Error,
    device::Transport,
    protocol::{Brightness, Color, Effect, IndicatorMode, LightingRequest, Palette, Speed},
};

pub const HELP: &str = "aulaf75ctl — AULA F75 wired / 2.4 GHz lighting control (Linux)

Usage: aulaf75ctl [--json] [--transport wired|wireless] <devices|status>
       aulaf75ctl [--json] battery [--transport wireless]
       aulaf75ctl [--json] [--transport wired|wireless] keymap
       aulaf75ctl sleep <60|120|never> --dry-run [--details --json]
       aulaf75ctl sleep <60|120|never> --apply --review <dry-run.json> [--json]
       aulaf75ctl [--json] [--transport wired|wireless] lighting color '#RRGGBB' [--dry-run]
       aulaf75ctl [--json] [--transport wired|wireless] lighting static '#RRGGBB' [--key <0-125>] --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting static '#RRGGBB' [--key <0-125>] --apply --review <dry-run.json>
       aulaf75ctl [--json] [--transport wired|wireless] lighting keys <key=#RRGGBB|slot:N=#RRGGBB>... --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting keys <assignment>... --apply --review <dry-run.json>
       aulaf75ctl [--transport wired|wireless] lighting export
       aulaf75ctl [--json] [--transport wired|wireless] lighting restore <layout.json> --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting restore <layout.json> --apply --review <dry-run.json>
       aulaf75ctl [--json] [--transport wired|wireless] lighting effect <name|id> --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting effect <name|id> --apply [--review <dry-run.json>]
       aulaf75ctl [--json] [--transport wired|wireless] lighting brightness <0-9> --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting brightness <0-9> --apply [--review <dry-run.json>]
       aulaf75ctl [--json] [--transport wired|wireless] lighting speed <0-4> --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting speed <0-4> --apply [--review <dry-run.json>]
       aulaf75ctl [--json] [--transport wired|wireless] lighting palette <name|0-7> --dry-run [--details]
       aulaf75ctl [--json] [--transport wired|wireless] lighting palette <name|0-7> --apply [--review <dry-run.json>]
       aulaf75ctl --help
       aulaf75ctl [--json] lighting <off|on> --dry-run [--details] --transport wired
       aulaf75ctl [--json] lighting <off|on> --apply [--review <dry-run.json>] --transport wired
       aulaf75ctl indicator status --transport wired [--json]
       aulaf75ctl indicator mode <off|blinking|slow-blinking|fixed-on> --transport wired --dry-run [--details --json]
       aulaf75ctl indicator mode <mode> --transport wired --apply [--review <dry-run.json>] [--json]
       aulaf75ctl --version

devices   Passive USB HID discovery; sends no protocol requests
status    Validate/read configuration over USB or the 2.4 GHz receiver
battery   Read the estimated battery percentage over the 2.4 GHz receiver
keymap    Read the Base and Fn layers without changing key bindings
sleep     Set the 2.4 GHz receiver sleep timeout (seconds or never)
--json    Emit one schema-versioned JSON object; diagnostics go to stderr
--dry-run Color preview: hardware-free packet; persistent lighting: read-only device-backed diff
--details Include full persistent lighting review data and packets (requires --json)

Color preview sends wired 0x08 or wireless 0x88 after mode checks.
The preview may be transient; its physical behavior is unverified. Unknown modes are rejected.
Persistent changes require --apply and save a snapshot before writing.
Stored RGB writes (static, keys, restore) require a matching review.
Lighting export emits a standalone RGB layout JSON file.
Native effect/brightness/speed/palette commands also accept --transport wireless.
Wireless static RGB edits the stored colors without changing the active effect.
Wireless stored RGB requires Self-defined mode. Indicator and session On/Off are wired-only.
Without a selection, persistent commands prefer wired, then a single receiver.
Wired color changes retain Studio's effect refresh; identical requests skip writes.
Default output is concise; --dry-run --details --json creates an applicable review.
Visible competing HID holders are rejected; the advisory lock is not exclusive.
Effect selection preserves saved brightness, speed, palette and per-key RGB.
Effect names/IDs: fixed-on(1), rainbow(3), self-defined(21), off(0),
and the other complete Studio effect names (see README).
IDs 9, 14 and 18 are recognized but rendered incorrectly on the tested F75.
Brightness changes only the active effect's saved level (0-9), preserving RGB.
Speed changes the active animation's saved level (0-4), where available, preserving palette.
Palettes: red(0), green(1), blue(2), yellow(3), magenta(4), cyan(5), white(6), random(7).
Palette selection preserves speed and requires a palette-capable active effect.
Off selects native effect 0; On restores a verified target for the same USB instance.
Session restoration ends on USB re-enumeration or reboot; no startup restoration.
Indicator mode changes only configuration byte 0x12; software-write behavior is physically unverified.
Close other keyboard-control applications before requesting status or a preview.
Run as your normal desktop user, never with sudo.";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Devices,
    Status,
    Battery,
    IndicatorStatus,
    ExportRgb,
    Keymap,
    Color(Color),
    Plan(LightingRequest),
    Apply {
        request: LightingRequest,
        review: Option<PathBuf>,
    },
    Help,
    Version,
}

pub struct Options {
    pub command: Command,
    pub transport: Option<Transport>,
    pub dry_run: bool,
}

pub fn parse(args: &[String]) -> Result<Options, Error> {
    let mut positional = Vec::new();
    let mut transport = None;
    let mut dry_run = false;
    let mut apply = false;
    let mut review = None;
    let mut details = false;
    let mut key = None;
    let json = args.iter().any(|arg| arg == "--json");
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => {}
            "--details" if !details => details = true,
            "--apply" if !apply => apply = true,
            "--review" if review.is_none() => {
                review = Some(PathBuf::from(
                    args.next().filter(|p| !p.starts_with('-')).ok_or_else(|| {
                        Error::new("invalid_arguments", "Expected --review <dry-run.json>")
                    })?,
                ));
            }
            "--dry-run" if !dry_run => dry_run = true,
            "--key" if key.is_none() => {
                key = Some(
                    args.next()
                        .and_then(|arg| arg.parse::<u8>().ok())
                        .filter(|&n| n < 126)
                        .ok_or_else(|| {
                            Error::new(
                                "invalid_key",
                                "Expected --key followed by an LED slot from 0 to 125",
                            )
                        })?,
                );
            }
            "--transport" if transport.is_none() => {
                transport = Some(match args.next().map(String::as_str) {
                    Some("wired") => Transport::Wired,
                    Some("wireless") => Transport::Wireless,
                    _ => {
                        return Err(Error::new(
                            "invalid_arguments",
                            "Expected --transport wired or wireless",
                        ));
                    }
                });
            }
            "--help" | "-h" if positional.is_empty() => {
                return Ok(Options {
                    command: Command::Help,
                    transport,
                    dry_run,
                });
            }
            "--version" | "-V" if positional.is_empty() => {
                return Ok(Options {
                    command: Command::Version,
                    transport,
                    dry_run,
                });
            }
            other
                if other.starts_with('-')
                    && !matches!(
                        positional.as_slice(),
                        ["lighting", "brightness" | "speed" | "palette"]
                    ) =>
            {
                return Err(Error::new(
                    "invalid_arguments",
                    "Unknown or duplicate option; see --help",
                ));
            }
            _ => positional.push(arg.as_str()),
        }
    }
    if key.is_some() && !matches!(positional.as_slice(), ["lighting", "static", _]) {
        return Err(Error::new(
            "invalid_arguments",
            "--key is only valid for lighting static",
        ));
    }
    let request = match positional.as_slice() {
        ["indicator", "mode", value] => {
            Some(LightingRequest::Indicator(IndicatorMode::parse(value)?))
        }
        ["lighting", "static", value] => {
            let color = Color::parse(value)?;
            Some(match key {
                Some(key) => LightingRequest::StaticKey(key, color),
                None => LightingRequest::Static(color),
            })
        }
        ["lighting", "restore", path] => {
            if !dry_run && !(apply && review.is_some()) {
                return Err(Error::new(
                    "approval_required",
                    "RGB restore requires --dry-run or --apply --review <dry-run.json>",
                ));
            }
            Some(LightingRequest::RestoreRgb(crate::rgb_layout::load(
                path.as_ref(),
            )?))
        }
        ["lighting", "keys", assignments @ ..] if !assignments.is_empty() => Some(
            LightingRequest::EditRgb(crate::rgb_layout::parse_edits(assignments)?),
        ),
        ["lighting", "effect", value] => Some(LightingRequest::Effect(Effect::parse(value)?)),
        ["sleep", value] => {
            if transport == Some(Transport::Wired) {
                return Err(Error::new(
                    "unsupported_transport",
                    "Sleep timeout is available only over the 2.4 GHz receiver",
                ));
            }
            transport = Some(Transport::Wireless);
            Some(LightingRequest::SleepTimeout(
                crate::protocol::SleepTimeout::parse(value)?,
            ))
        }
        ["lighting", "brightness", value] => {
            Some(LightingRequest::Brightness(Brightness::parse(value)?))
        }
        ["lighting", "speed", value] => Some(LightingRequest::Speed(Speed::parse(value)?)),
        ["lighting", "palette", value] => Some(LightingRequest::Palette(Palette::parse(value)?)),
        ["lighting", "off"] => Some(LightingRequest::Power(crate::power::Action::Off)),
        ["lighting", "on"] => Some(LightingRequest::Power(crate::power::Action::On)),
        _ => None,
    };
    if details && (!dry_run || !json || request.is_none()) {
        return Err(Error::new(
            "invalid_arguments",
            "--details is only valid for persistent changes with --dry-run --json",
        ));
    }
    let command = if let Some(request) = request {
        if transport == Some(Transport::Wireless) {
            crate::wireless::require_supported(&request)?;
        }
        if apply && !dry_run {
            if request.requires_review() && review.is_none() {
                return Err(Error::new(
                    "approval_required",
                    "This command requires --apply --review <dry-run.json>; no hardware was opened",
                ));
            }
            return Ok(Options {
                command: Command::Apply { request, review },
                transport,
                dry_run: false,
            });
        }
        if !dry_run {
            return Err(Error::new(
                "approval_required",
                "Use --dry-run to preview changes or explicitly use --apply; no hardware was opened",
            ));
        }
        Command::Plan(request)
    } else {
        match positional.as_slice() {
            ["devices"] => Command::Devices,
            ["status"] => Command::Status,
            ["lighting", "export"] => Command::ExportRgb,
            ["keymap"] => Command::Keymap,
            ["battery"] => {
                if transport == Some(Transport::Wired) {
                    return Err(Error::new(
                        "unsupported_transport",
                        "Battery status is available only over the 2.4 GHz receiver",
                    ));
                }
                transport = Some(Transport::Wireless);
                Command::Battery
            }
            ["indicator", "status"] => {
                if transport == Some(Transport::Wireless) {
                    return Err(Error::new(
                        "unsupported_transport",
                        "Charging indicator control is wired-only",
                    ));
                }
                Command::IndicatorStatus
            }
            ["lighting", "color", rgb] => Command::Color(Color::parse(rgb)?),
            [] => Command::Help,
            _ => {
                return Err(Error::new(
                    "invalid_arguments",
                    "Unknown command; see --help for the supported commands",
                ));
            }
        }
    };
    if apply || review.is_some() {
        return Err(Error::new(
            "invalid_arguments",
            "--apply is only valid for persistent changes without --dry-run; --review requires --apply",
        ));
    }
    if dry_run && !matches!(command, Command::Color(_) | Command::Plan(_)) {
        return Err(Error::new(
            "invalid_arguments",
            "--dry-run is only valid for color preview and persistent changes",
        ));
    }
    Ok(Options {
        command,
        transport,
        dry_run,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_selects_receiver_and_requires_review_for_apply() {
        let parse_args =
            |args: &[&str]| parse(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>());
        for value in ["60", "120", "never"] {
            let options = parse_args(&["sleep", value, "--dry-run"]).unwrap();
            assert_eq!(options.transport, Some(Transport::Wireless));
            assert!(matches!(
                options.command,
                Command::Plan(LightingRequest::SleepTimeout(_))
            ));
        }
        for (args, code) in [
            (&["sleep", "90", "--dry-run"][..], "invalid_sleep_timeout"),
            (
                &["sleep", "60", "--transport", "wired", "--dry-run"][..],
                "unsupported_transport",
            ),
            (&["sleep", "never", "--apply"][..], "approval_required"),
        ] {
            assert_eq!(parse_args(args).err().unwrap().code, code);
        }
    }

    #[test]
    fn battery_selects_the_receiver_and_rejects_wired() {
        let parse_args =
            |args: &[&str]| parse(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>());
        for args in [
            &["battery"][..],
            &["battery", "--transport", "wireless"][..],
        ] {
            let options = parse_args(args).unwrap();
            assert_eq!(options.command, Command::Battery);
            assert_eq!(options.transport, Some(Transport::Wireless));
        }
        assert_eq!(
            parse_args(&["battery", "--transport", "wired"])
                .err()
                .unwrap()
                .code,
            "unsupported_transport"
        );
    }

    #[test]
    fn wireless_lighting_commands_apply_with_or_without_review() {
        for (command, value) in [
            ("effect", "rainbow"),
            ("effect", "21"),
            ("brightness", "4"),
            ("speed", "2"),
            ("palette", "green"),
        ] {
            let args = [
                "lighting",
                command,
                value,
                "--transport",
                "wireless",
                "--dry-run",
                "--details",
                "--json",
            ]
            .map(String::from);
            let parsed = parse(&args).unwrap();
            assert_eq!(parsed.transport, Some(Transport::Wireless));
            assert!(parsed.dry_run);
            let args = [
                "lighting",
                command,
                value,
                "--transport",
                "wireless",
                "--apply",
                "--review",
                "review.json",
            ]
            .map(String::from);
            assert!(matches!(
                parse(&args).unwrap().command,
                Command::Apply { .. }
            ));
            let args = [
                "lighting",
                command,
                value,
                "--transport",
                "wireless",
                "--apply",
            ]
            .map(String::from);
            assert!(matches!(
                parse(&args).unwrap().command,
                Command::Apply { review: None, .. }
            ));
        }
        let args = [
            "lighting",
            "color",
            "#89b4fa",
            "--transport",
            "wireless",
            "--dry-run",
        ]
        .map(String::from);
        assert!(matches!(parse(&args).unwrap().command, Command::Color(_)));
    }

    #[test]
    fn indicator_commands_require_exact_names_and_wired_transport() {
        let args = ["indicator", "status", "--transport", "wired", "--json"].map(String::from);
        assert_eq!(parse(&args).unwrap().command, Command::IndicatorStatus);
        for (name, mode) in [
            ("off", IndicatorMode::Off),
            ("blinking", IndicatorMode::Blinking),
            ("slow-blinking", IndicatorMode::SlowBlinking),
            ("fixed-on", IndicatorMode::FixedOn),
        ] {
            let args = [
                "indicator",
                "mode",
                name,
                "--dry-run",
                "--details",
                "--json",
                "--transport",
                "wired",
            ]
            .map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Plan(LightingRequest::Indicator(mode))
            );
            let args =
                ["indicator", "mode", name, "--apply", "--review", "r.json"].map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Apply {
                    request: LightingRequest::Indicator(mode),
                    review: Some(PathBuf::from("r.json"))
                }
            );
        }
        for name in [
            "0",
            "3",
            "on",
            "blink",
            "slow_blinking",
            "fixed_on",
            "Fixed-On",
            "OFF",
            "",
        ] {
            let args = ["indicator", "mode", name, "--dry-run"].map(String::from);
            assert!(parse(&args).is_err(), "{name}");
        }
        for args in [
            vec!["indicator", "mode", "off"],
            vec!["indicator", "mode", "off", "--review", "r.json"],
            vec!["indicator", "mode", "off", "--dry-run", "--details"],
            vec![
                "indicator",
                "mode",
                "off",
                "--dry-run",
                "--apply",
                "--review",
                "r.json",
            ],
            vec![
                "indicator",
                "mode",
                "off",
                "--dry-run",
                "--transport",
                "wireless",
            ],
            vec!["indicator", "status", "--transport", "wireless"],
            vec!["indicator", "status", "--dry-run"],
            vec!["indicator", "status", "--apply", "--review", "r.json"],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn power_requires_explicit_apply_and_wired_transport() {
        for (name, action) in [
            ("off", crate::power::Action::Off),
            ("on", crate::power::Action::On),
        ] {
            let args = [
                "lighting",
                name,
                "--dry-run",
                "--details",
                "--json",
                "--transport",
                "wired",
            ]
            .map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Plan(LightingRequest::Power(action))
            );
            let args = ["lighting", name, "--apply", "--review", "r.json"].map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Apply {
                    request: LightingRequest::Power(action),
                    review: Some(PathBuf::from("r.json"))
                }
            );
            for args in [
                vec!["lighting", name],
                vec!["lighting", name, "--review", "r.json"],
                vec!["lighting", name, "--dry-run", "--details"],
                vec![
                    "lighting",
                    name,
                    "--dry-run",
                    "--apply",
                    "--review",
                    "r.json",
                ],
                vec!["lighting", name, "--dry-run", "--transport", "wireless"],
            ] {
                assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
            }
        }
    }

    #[test]
    fn palette_names_indices_and_approval_are_strict() {
        for (index, name) in [
            "red", "green", "blue", "yellow", "magenta", "cyan", "white", "random",
        ]
        .into_iter()
        .enumerate()
        {
            let palette = Palette::parse(name).unwrap();
            assert_eq!(palette.index, index as u8);
            assert_eq!(palette.name, name);
            assert_eq!(Palette::parse(&name.to_uppercase()).unwrap(), palette);
            assert_eq!(Palette::parse(&index.to_string()).unwrap(), palette);
            let args = [
                "lighting",
                "palette",
                name,
                "--dry-run",
                "--details",
                "--json",
            ]
            .map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Plan(LightingRequest::Palette(palette))
            );
        }
        let args = [
            "lighting",
            "palette",
            "Green",
            "--apply",
            "--review",
            "r.json",
            "--transport",
            "wired",
        ]
        .map(String::from);
        assert_eq!(
            parse(&args).unwrap().command,
            Command::Apply {
                request: LightingRequest::Palette(Palette::parse("1").unwrap()),
                review: Some(PathBuf::from("r.json"))
            }
        );
        for value in [
            "purple",
            "8",
            "255",
            "256",
            "-1",
            "1.5",
            "#ff0000",
            "+1",
            "",
            "white extra",
        ] {
            let args = ["lighting", "palette", value, "--dry-run", "--json"].map(String::from);
            assert_eq!(
                parse(&args).err().unwrap().code,
                "invalid_palette",
                "{value}"
            );
        }
        for args in [
            vec!["lighting", "palette", "red"],
            vec!["lighting", "palette", "red", "--review", "r.json"],
            vec![
                "lighting",
                "palette",
                "red",
                "--dry-run",
                "--apply",
                "--review",
                "r.json",
            ],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn speed_is_bounded_and_requires_explicit_apply() {
        for value in ["0", "4"] {
            let args = [
                "lighting",
                "speed",
                value,
                "--dry-run",
                "--details",
                "--json",
            ]
            .map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Plan(LightingRequest::Speed(Speed::parse(value).unwrap()))
            );
        }
        let args = [
            "lighting",
            "speed",
            "2",
            "--apply",
            "--review",
            "review.json",
            "--transport",
            "wired",
        ]
        .map(String::from);
        assert_eq!(
            parse(&args).unwrap().command,
            Command::Apply {
                request: LightingRequest::Speed(Speed::parse("2").unwrap()),
                review: Some(PathBuf::from("review.json"))
            }
        );
        for value in ["-1", "5", "255", "256", "2.5", "fast", "+2", ""] {
            let args = ["lighting", "speed", value, "--dry-run", "--json"].map(String::from);
            assert_eq!(parse(&args).err().unwrap().code, "invalid_speed", "{value}");
        }
        for args in [
            vec!["lighting", "speed", "2"],
            vec!["lighting", "speed", "2", "--review", "r.json"],
            vec![
                "lighting",
                "speed",
                "2",
                "--dry-run",
                "--apply",
                "--review",
                "r.json",
            ],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn brightness_is_bounded_and_requires_explicit_apply() {
        for value in ["0", "9"] {
            let args = [
                "lighting",
                "brightness",
                value,
                "--dry-run",
                "--details",
                "--transport",
                "wired",
                "--json",
            ]
            .map(String::from);
            assert_eq!(
                parse(&args).unwrap().command,
                Command::Plan(LightingRequest::Brightness(
                    Brightness::parse(value).unwrap()
                ))
            );
        }
        let args = [
            "lighting",
            "brightness",
            "5",
            "--apply",
            "--review",
            "review.json",
            "--transport",
            "wired",
        ]
        .map(String::from);
        assert_eq!(
            parse(&args).unwrap().command,
            Command::Apply {
                request: LightingRequest::Brightness(Brightness::parse("5").unwrap()),
                review: Some(PathBuf::from("review.json"))
            }
        );
        for value in ["-1", "10", "256", "1.5", "five", "+5", ""] {
            let args = ["lighting", "brightness", value, "--dry-run", "--json"].map(String::from);
            assert_eq!(
                parse(&args).err().unwrap().code,
                "invalid_brightness",
                "{value}"
            );
        }
        for args in [
            vec!["lighting", "brightness", "5"],
            vec!["lighting", "brightness", "5", "--review", "r.json"],
            vec![
                "lighting",
                "brightness",
                "5",
                "--dry-run",
                "--apply",
                "--review",
                "r.json",
            ],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn effect_selection_requires_explicit_apply_and_rejects_unknown_names() {
        let args = [
            "lighting",
            "effect",
            "rainbow",
            "--dry-run",
            "--details",
            "--transport",
            "wired",
            "--json",
        ]
        .map(String::from);
        assert_eq!(
            parse(&args).unwrap().command,
            Command::Plan(LightingRequest::Effect(Effect::from_id(3).unwrap()))
        );
        let args = [
            "lighting",
            "effect",
            "18",
            "--apply",
            "--review",
            "review.json",
        ]
        .map(String::from);
        assert_eq!(
            parse(&args).unwrap().command,
            Command::Apply {
                request: LightingRequest::Effect(Effect::from_id(18).unwrap()),
                review: Some(PathBuf::from("review.json"))
            }
        );
        for args in [
            vec!["lighting", "effect", "rainbow"],
            vec![
                "lighting",
                "effect",
                "rainbow",
                "--dry-run",
                "--apply",
                "--review",
                "r.json",
            ],
            vec!["lighting", "effect", "rain", "--dry-run"],
            vec!["lighting", "effect", "19", "--dry-run"],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
    }

    #[test]
    fn wired_indicator_and_power_accept_direct_apply() {
        for args in [
            &["indicator", "mode", "off", "--apply"][..],
            &["lighting", "off", "--apply"],
            &["lighting", "on", "--apply"],
        ] {
            let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
            assert!(matches!(
                parse(&args).unwrap().command,
                Command::Apply { review: None, .. }
            ));
        }
    }

    #[test]
    fn persistent_authorization_is_specific_to_static_and_incompatible_with_dry_run() {
        let valid = [
            "lighting",
            "static",
            "#ff0000",
            "--apply",
            "--review",
            "review.json",
        ]
        .map(String::from);
        let options = parse(&valid).unwrap();
        assert_eq!(
            options.command,
            Command::Apply {
                request: LightingRequest::Static(Color([255, 0, 0])),
                review: Some(PathBuf::from("review.json"))
            }
        );
        for args in [
            vec!["status", "--details", "--json"],
            vec!["lighting", "static", "#ff0000", "--details", "--json"],
            vec!["lighting", "static", "#ff0000", "--dry-run", "--details"],
            vec!["devices", "--apply", "--review", "r.json"],
            vec!["status", "--apply", "--review", "r.json"],
            vec![
                "lighting", "color", "#89b4fa", "--apply", "--review", "r.json",
            ],
            vec!["lighting", "static", "#89b4fa", "--apply"],
            vec!["lighting", "static", "#89b4fa", "--review", "r.json"],
            vec![
                "lighting",
                "static",
                "#89b4fa",
                "--apply",
                "--review",
                "r.json",
                "--dry-run",
            ],
            vec!["lighting", "static", "#89b4fa", "--key", "126", "--dry-run"],
            vec!["lighting", "color", "#89b4fa", "--key", "1", "--dry-run"],
        ] {
            assert!(parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).is_err());
        }
        let detailed = [
            "lighting",
            "static",
            "#ff0000",
            "--dry-run",
            "--details",
            "--json",
        ]
        .map(String::from);
        assert_eq!(
            parse(&detailed).unwrap().command,
            Command::Plan(LightingRequest::Static(Color([255, 0, 0])))
        );
        let args = [
            "lighting",
            "static",
            "#ff0000",
            "--key",
            "125",
            "--transport",
            "wireless",
            "--apply",
            "--review",
            "review.json",
        ]
        .map(String::from);
        assert_eq!(
            parse(&args).unwrap().command,
            Command::Apply {
                request: LightingRequest::StaticKey(125, Color([255, 0, 0])),
                review: Some(PathBuf::from("review.json")),
            }
        );
    }
}
