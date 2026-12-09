//! Receiver protocol. Never send wired reports or factory configuration here.
use std::time::{Duration, Instant};

use crate::{Error, protocol};

pub const REPORT_LEN: usize = 20;
const CHUNK: usize = 14;
const TIMEOUT: Duration = Duration::from_secs(2);
pub type Packet = [u8; REPORT_LEN];

// The I/O seam also makes truncated reads, missing chunks and stale ACKs testable.
pub trait Io {
    fn send(&mut self, packet: &Packet) -> Result<(), Error>;
    fn receive(&mut self, timeout: Duration) -> Result<Vec<u8>, Error>;
}

fn checksum(packet: &[u8]) -> u8 {
    packet[..19].iter().fold(0u8, |sum, b| sum.wrapping_add(*b))
}

fn frame(command: u8, total: u8, index: u8, flags: u8, data: &[u8]) -> Packet {
    assert!(data.len() <= CHUNK);
    let mut packet = [0; REPORT_LEN];
    packet[..5].copy_from_slice(&[0x13, command, total, index, flags | data.len() as u8]);
    packet[5..5 + data.len()].copy_from_slice(data);
    packet[19] = checksum(&packet);
    packet
}

// Fixed read allowlist: 0x06 on this transport is RESET, never a matrix read.
#[derive(Clone, Copy)]
pub enum Read {
    Configuration,
    Matrix,
    Battery,
    Keymap(protocol::Layer),
}

impl Read {
    fn command(self) -> u8 {
        match self {
            Self::Configuration => 0x44,
            Self::Matrix => 0x42,
            Self::Battery => 0x4a,
            Self::Keymap(_) => 0x41,
        }
    }
    fn length(self) -> usize {
        match self {
            Self::Configuration => protocol::CONFIG_LEN,
            // This receiver returns the 126 RGB entries, without a trailer.
            Self::Matrix => protocol::LIVE_RGB_LEN,
            Self::Battery => 2,
            Self::Keymap(_) => protocol::KEYMAP_LEN,
        }
    }
    fn flags(self) -> u8 {
        match self {
            Self::Keymap(layer) => (layer as u8) << 4,
            _ => 0,
        }
    }
}

fn receive(io: &mut impl Io, deadline: Instant) -> Result<Vec<u8>, Error> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::new(
                "wireless_timeout",
                "Receiver response timed out; wake the keyboard and check its 2.4 GHz connection",
            ));
        }
        let packet = io.receive(left)?;
        if packet.is_empty() {
            return Err(Error::new(
                "wireless_timeout",
                "Receiver response timed out; wake the keyboard and check its 2.4 GHz connection",
            ));
        }
        // The same interface multiplexes typing, mouse and consumer reports.
        if packet[0] != 0x13 {
            continue;
        }
        if packet.len() != REPORT_LEN {
            return Err(Error::new(
                "wireless_frame_length",
                "Receiver returned an incomplete or oversized report",
            ));
        }
        if packet[19] != checksum(&packet) {
            return Err(Error::new(
                "wireless_checksum",
                "Receiver response checksum is invalid",
            ));
        }
        return Ok(packet);
    }
}

pub fn read(io: &mut impl Io, kind: Read) -> Result<Vec<u8>, Error> {
    match read_once(io, kind) {
        Err(first)
            if matches!(
                first.code,
                "wireless_timeout" | "wireless_incomplete_response"
            ) =>
        {
            // A read request is safe to repeat. Never merge chunks across
            // attempts: doing so could manufacture a mixed configuration.
            std::thread::sleep(Duration::from_millis(50));
            read_once(io, kind).map_err(|last| {
                if last.code == "wireless_timeout" {
                    first
                } else {
                    last
                }
            })
        }
        result => result,
    }
}

fn read_once(io: &mut impl Io, kind: Read) -> Result<Vec<u8>, Error> {
    let command = kind.command();
    let length = kind.length();
    let total = length.div_ceil(CHUNK);
    let flags = kind.flags();
    io.send(&frame(command, 1, 0, flags, &[]))?;
    let deadline = Instant::now() + TIMEOUT;
    let mut data = vec![0; length];
    let mut seen = vec![false; total];
    while seen.iter().any(|got| !got) {
        let packet = receive(io, deadline).map_err(|e| {
            if e.code == "wireless_timeout" && seen.iter().any(|got| *got) {
                Error::new(
                    "wireless_incomplete_response",
                    "Receiver returned only part of the requested data; no partial state was used",
                )
            } else {
                e
            }
        })?;
        if packet[1] & 0x7f != command {
            continue;
        }
        if packet[1] & 0x80 != 0 || packet[2] & 0x80 != 0 {
            return Err(Error::new(
                "wireless_rejected",
                "Receiver rejected the read request",
            ));
        }
        let index = usize::from(packet[3]);
        if usize::from(packet[2]) != total || index >= total {
            return Err(Error::new(
                "wireless_chunk",
                "Receiver response has an unexpected fragment count or index",
            ));
        }
        let start = index * CHUNK;
        let expected = CHUNK.min(length - start);
        if packet[4] & 0xf0 != flags {
            return Err(Error::new(
                "wireless_chunk",
                "Receiver response has an unexpected subcommand",
            ));
        }
        let count = usize::from(packet[4] & 0x0f);
        if count != expected && !(matches!(kind, Read::Battery) && count == 1) {
            return Err(Error::new(
                "wireless_chunk",
                "Receiver response has an unexpected fragment length or subcommand",
            ));
        }
        if matches!(kind, Read::Battery) {
            return Ok(packet[5..5 + count].to_vec());
        }
        if seen[index] && data[start..start + count] != packet[5..5 + count] {
            return Err(Error::new(
                "wireless_conflicting_fragment",
                "Receiver returned conflicting copies of a fragment",
            ));
        }
        data[start..start + count].copy_from_slice(&packet[5..5 + count]);
        seen[index] = true;
    }
    if matches!(kind, Read::Configuration) {
        protocol::parse_config_payload(&data)?;
    }
    Ok(data)
}

#[derive(serde::Serialize)]
pub struct Battery {
    pub estimated_percent: u8,
    pub extra_byte: Option<u8>,
}

pub fn battery(io: &mut impl Io) -> Result<Battery, Error> {
    let data = read(io, Read::Battery)?;
    if data[0] > 100 {
        return Err(Error::new(
            "wireless_battery_unavailable",
            "Receiver did not report a battery value in the 0–100 range",
        ));
    }
    Ok(Battery {
        estimated_percent: data[0],
        extra_byte: data.get(1).copied(),
    })
}

/// Adapt validated payloads to the existing planner/executor's internal read
/// representation. These feature-report headers are NEVER sent to the radio.
pub fn read_report(io: &mut impl Io, kind: crate::device::ReadReport) -> Result<Vec<u8>, Error> {
    use crate::device::ReadReport;
    let (header, data) = match kind {
        ReadReport::Configuration => (protocol::config_request(), read(io, Read::Configuration)?),
        ReadReport::StaticMatrix => (protocol::matrix_request(), read(io, Read::Matrix)?),
        ReadReport::Model => {
            return Err(Error::new(
                "wireless_model_unavailable",
                "No verified wireless model-query command is known",
            ));
        }
    };
    let mut reply = header.to_vec();
    reply[8..8 + data.len()].copy_from_slice(&data);
    Ok(reply)
}

pub fn parse_config(bytes: &[u8]) -> Result<protocol::Configuration, Error> {
    let mut config = protocol::parse_config_payload(bytes)?;
    // The receiver's later parameter slots and indicator mapping have not
    // been established. Expose raw bytes, without borrowing wired semantics.
    config.charging_indicator.mode = None;
    config.sleep_timeout_seconds =
        protocol::SleepTimeout::decode(bytes[protocol::SLEEP_TIMEOUT_OFFSET]);
    if config.active_effect.is_some_and(|e| e.id == 21) {
        config.parameter_offset = None;
        config.brightness = None;
        config.speed_raw = None;
        config.color_index_raw = None;
    }
    Ok(config)
}

pub fn require_supported(request: &protocol::LightingRequest) -> Result<(), Error> {
    if request.power().is_some() || request.indicator().is_some() {
        return Err(Error::new(
            "unsupported_wireless_operation",
            "Wireless does not support indicator control or session On/Off. Use wired for these operations",
        ));
    }
    Ok(())
}

pub fn prepare(
    request: &protocol::LightingRequest,
    config: &protocol::Configuration,
    matrix: &[u8],
) -> Result<protocol::LightingPlan, Error> {
    require_supported(request)?;
    if request.brightness().is_some() && config.active_effect.is_some_and(|e| e.id == 21) {
        return Err(Error::new(
            "unsupported_brightness",
            "Wireless Self-defined parameter offsets are unverified; no write was planned",
        ));
    }
    let mut plan = if let Some(timeout) = request.sleep_timeout() {
        protocol::prepare_sleep_timeout(config, matrix, timeout)?
    } else if request.is_stored_rgb() {
        protocol::prepare_stored_rgb(config, matrix, request, true)?
    } else if let Some(effect) = request.effect() {
        protocol::prepare_effect_for_transport(config, matrix, effect, true, None)?
    } else {
        request.prepare(config, matrix)?
    };
    plan.transport = Some(crate::device::Transport::Wireless);
    if plan.rgb.is_some() || plan.edits.is_some() {
        plan.rendering = "stored_rgb";
    }
    plan.configuration_refresh = false;
    // The six internal padding bytes exist only to reuse the wired planner.
    // They are not observed receiver data and are never transmitted.
    plan.review_state
        .matrix_hex
        .truncate(protocol::LIVE_RGB_LEN * 2);
    plan.steps = [
        protocol::WriteStep::Matrix,
        protocol::WriteStep::Configuration,
    ]
    .into_iter()
    .flat_map(|step| write_packets(&plan, step))
    .map(|p| protocol::PlannedPacket {
        command: p[1],
        payload_length: usize::from(p[4]),
        packet_hex: hex(&p),
    })
    .collect();
    Ok(plan)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn packets(command: u8, data: &[u8]) -> Vec<Packet> {
    let total = data.len().div_ceil(CHUNK) as u8;
    data.chunks(CHUNK)
        .enumerate()
        .map(|(i, data)| frame(command, total, i as u8, 0, data))
        .collect()
}

fn write_packets(plan: &protocol::LightingPlan, step: protocol::WriteStep) -> Vec<Packet> {
    match step {
        protocol::WriteStep::Matrix if !plan.matrix_diff.is_empty() => {
            packets(0x02, &plan.matrix[..protocol::LIVE_RGB_LEN])
        }
        protocol::WriteStep::Configuration if !plan.configuration_diff.is_empty() => {
            packets(0x04, &plan.configuration)
        }
        _ => Vec::new(),
    }
}

pub fn write_step(
    io: &mut impl Io,
    plan: &protocol::LightingPlan,
    step: protocol::WriteStep,
) -> Result<(), Error> {
    let packets = write_packets(plan, step);
    if plan.transport != Some(crate::device::Transport::Wireless) || packets.is_empty() {
        return Err(Error::new(
            "unsupported_report",
            "No wireless write is planned for this step",
        ));
    }
    for packet in packets {
        io.send(&packet)?;
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let ack = receive(io, deadline)?;
            if ack[1] & 0x7f != packet[1] {
                continue;
            }
            if ack[1] & 0x80 != 0 || ack[2] & 0x80 != 0 {
                return Err(Error::new(
                    "wireless_rejected",
                    "Receiver rejected a write fragment; transfer state is uncertain. No retry or rollback was attempted",
                ));
            }
            if ack[2] != packet[2] || ack[3] != packet[3] || ack[4] != packet[4] {
                return Err(Error::new(
                    "wireless_ack_mismatch",
                    "Receiver acknowledgement does not match the current fragment; stopped without retry or rollback",
                ));
            }
            break;
        }
    }
    Ok(())
}

/// The receiver's real-time subcommand 2 sets the entire board from one RGB triplet.
pub fn preview_packet(color: protocol::Color) -> Packet {
    frame(0x88, 1, 0, 0x20, &color.0)
}

pub fn preview(io: &mut impl Io, color: protocol::Color) -> Result<protocol::Configuration, Error> {
    let config = parse_config(&read(io, Read::Configuration)?)?;
    protocol::require_preview_mode(&config)?;
    io.send(&preview_packet(color)).map_err(|_| Error::new("lighting_transfer_uncertain", "Wireless color transfer failed or was incomplete; its visible effect is unknown. No retry was attempted"))?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};

    // Read from the connected Compx 3554:fa09 F75 on 2026-11-02.
    fn config() -> Vec<u8> {
        let hex = "0003030200000404070001200100010000000000020100ff0200010001000301000000000000000000000000000000000000000000000000ffff05310721093709310930093109300937093709370937093209370937093709170937093109000931074707470744074407440744074407440744040104040404040404045aa5";
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[derive(Default)]
    struct Fake {
        replies: VecDeque<Vec<u8>>,
        sent: Vec<Packet>,
        send_failure: Option<usize>,
        disconnected: bool,
    }
    impl Io for Fake {
        fn send(&mut self, p: &Packet) -> Result<(), Error> {
            self.sent.push(*p);
            if self.send_failure == Some(self.sent.len()) {
                return Err(Error::new("disconnected", "Synthetic disconnect"));
            }
            Ok(())
        }
        fn receive(&mut self, _: Duration) -> Result<Vec<u8>, Error> {
            if self.disconnected {
                return Err(Error::new("disconnected", "Synthetic disconnect"));
            }
            Ok(self.replies.pop_front().unwrap_or_default())
        }
    }
    fn responses(command: u8, bytes: &[u8]) -> VecDeque<Vec<u8>> {
        packets(command, bytes)
            .into_iter()
            .map(|p| p.to_vec())
            .collect()
    }
    fn fake() -> Fake {
        Fake {
            replies: responses(0x44, &config()),
            ..Fake::default()
        }
    }
    fn fix_checksum(p: &mut [u8]) {
        p[19] = checksum(p);
    }
    fn plan() -> protocol::LightingPlan {
        let config = parse_config(&config()).unwrap();
        let matrix = protocol::matrix_request();
        prepare(
            &protocol::LightingRequest::Brightness(protocol::Brightness::parse("4").unwrap()),
            &config,
            &matrix,
        )
        .unwrap()
    }

    #[test]
    fn sleep_timeout_plans_only_change_the_verified_receiver_byte() {
        let mut raw = config();
        let offset = protocol::SLEEP_TIMEOUT_OFFSET;
        raw[offset] = 2;
        let matrix = protocol::matrix_request();
        for (value, encoded, seconds) in [("60", 2, 60), ("120", 4, 120), ("never", 0, 0)] {
            let request = protocol::LightingRequest::SleepTimeout(
                protocol::SleepTimeout::parse(value).unwrap(),
            );
            let current = parse_config(&raw).unwrap();
            assert_eq!(current.sleep_timeout_seconds, Some(60));
            let plan = prepare(&request, &current, &matrix).unwrap();
            let mut expected = raw.clone();
            expected[offset] = encoded;
            assert_eq!(plan.configuration.as_slice(), expected);
            assert_eq!(
                parse_config(&expected).unwrap().sleep_timeout_seconds,
                Some(seconds)
            );
            assert_eq!(plan.requested_sleep_timeout_seconds, Some(seconds));
            assert!(plan.matrix_diff.is_empty());
            assert_eq!(plan.no_op, encoded == 2);
            assert_eq!(plan.steps.len(), if encoded == 2 { 0 } else { 10 });
            assert!(plan.steps.iter().all(|packet| packet.command == 4));
            assert_eq!(
                request.prepare(&current, &matrix).unwrap_err().code,
                "unsupported_transport"
            );
        }
        raw[offset] = 3;
        let current = parse_config(&raw).unwrap();
        let request =
            protocol::LightingRequest::SleepTimeout(protocol::SleepTimeout::parse("60").unwrap());
        assert_eq!(current.sleep_timeout_seconds, None);
        assert_eq!(
            prepare(&request, &current, &matrix).unwrap_err().code,
            "unsupported_sleep_timeout"
        );
    }

    #[test]
    fn captured_configuration_and_framing_match_the_shared_native_fields() {
        let mut io = fake();
        let raw = read(&mut io, Read::Configuration).unwrap();
        assert_eq!(io.sent, [frame(0x44, 1, 0, 0, &[])]);
        assert_eq!(io.sent[0][19], 0x58);
        let c = parse_config(&raw).unwrap();
        assert_eq!(c.active_effect.unwrap().id, 1);
        assert_eq!((c.brightness, c.color_index), (Some(5), Some(1)));
        assert!(c.charging_indicator.mode.is_none());
        let plan = plan();
        assert_eq!(plan.configuration_diff.len(), 1);
        assert_eq!(plan.configuration_diff[0].offset, 58);
        assert_eq!(
            plan.configuration[14], 1,
            "wireless-only baseline flag is preserved"
        );
        assert_eq!(plan.steps.len(), 10);
        assert_eq!(&plan.steps[0].packet_hex[..10], "13040a000e");
        assert_eq!(&plan.steps[9].packet_hex[..14], "13040a09025aa5");
        assert_eq!(plan.review_state.matrix_hex.len(), 378 * 2);
    }

    #[test]
    fn fragmented_reads_handle_multiplexed_reports_reordering_and_identical_duplicates() {
        let mut io = fake();
        io.replies.make_contiguous().reverse();
        io.replies.push_front(io.replies.front().unwrap().clone());
        io.replies.push_front(vec![4, 0, 0]); // typing
        io.replies.push_front(frame(7, 1, 0, 0, &[1]).to_vec()); // unrelated vendor event
        assert_eq!(read(&mut io, Read::Configuration).unwrap(), config());
        assert_eq!(io.sent.len(), 1);
        let mut io = Fake {
            replies: responses(0x42, &[12; 378]),
            ..Fake::default()
        };
        let reply = read_report(&mut io, crate::device::ReadReport::StaticMatrix).unwrap();
        let matrix = protocol::parse_matrix(&reply).unwrap();
        assert_eq!(&matrix[..378], &[12; 378]);
        assert_eq!(
            &matrix[378..],
            &[0; 6],
            "internal padding is never claimed as observed radio data"
        );
        assert_eq!(io.sent[0][1], 0x42);
    }

    #[test]
    fn invalid_incomplete_and_conflicting_reads_fail_closed() {
        for (case, code) in [
            (0, "wireless_frame_length"),
            (1, "wireless_checksum"),
            (2, "wireless_chunk"),
            (3, "wireless_chunk"),
            (4, "wireless_chunk"),
            (5, "wireless_rejected"),
        ] {
            let mut io = fake();
            let p = io.replies.front_mut().unwrap();
            match case {
                0 => {
                    p.pop();
                }
                1 => p[19] ^= 1,
                2 => {
                    p[2] = 9;
                    fix_checksum(p);
                }
                3 => {
                    p[3] = 10;
                    fix_checksum(p);
                }
                4 => {
                    p[4] = 0x1e;
                    fix_checksum(p);
                }
                5 => {
                    p[2] |= 0x80;
                    fix_checksum(p);
                }
                _ => unreachable!(),
            }
            assert_eq!(read(&mut io, Read::Configuration).unwrap_err().code, code);
            assert_eq!(io.sent.len(), 1);
        }
        let mut io = fake();
        let mut conflict = io.replies[0].clone();
        conflict[5] ^= 1;
        fix_checksum(&mut conflict);
        io.replies.insert(1, conflict);
        assert_eq!(
            read(&mut io, Read::Configuration).unwrap_err().code,
            "wireless_conflicting_fragment"
        );
        let mut io = fake();
        io.replies.pop_back();
        assert_eq!(
            read(&mut io, Read::Configuration).unwrap_err().code,
            "wireless_incomplete_response"
        );
        let mut io = Fake::default();
        assert_eq!(
            read(&mut io, Read::Configuration).unwrap_err().code,
            "wireless_timeout"
        );
        let mut io = Fake {
            disconnected: true,
            ..fake()
        };
        assert_eq!(
            read(&mut io, Read::Configuration).unwrap_err().code,
            "disconnected"
        );
        let mut bytes = config();
        bytes[127] = 0;
        let mut io = Fake {
            replies: responses(0x44, &bytes),
            ..Fake::default()
        };
        assert_eq!(
            read(&mut io, Read::Configuration).unwrap_err().code,
            "invalid_signature"
        );
    }

    #[test]
    fn read_retry_discards_partial_state_and_uses_one_complete_new_response() {
        let mut io = fake();
        io.replies.pop_back();
        io.replies.push_back(Vec::new());
        let mut newer = config();
        newer[14] = 7;
        io.replies.extend(responses(0x44, &newer));
        assert_eq!(read(&mut io, Read::Configuration).unwrap(), newer);
        assert_eq!(io.sent.len(), 2);
        let mut io = Fake::default();
        assert_eq!(
            read(&mut io, Read::Matrix).unwrap_err().code,
            "wireless_timeout"
        );
        assert_eq!(io.sent.len(), 2, "read retries are bounded");
    }

    #[test]
    fn battery_accepts_one_or_two_bytes_without_writing_settings() {
        for (payload, percent, extra) in [(&[0][..], 0, None), (&[100, 1][..], 100, Some(1))] {
            let mut io = Fake {
                replies: responses(0x4a, payload),
                ..Fake::default()
            };
            let status = battery(&mut io).unwrap();
            assert_eq!(
                (status.estimated_percent, status.extra_byte),
                (percent, extra)
            );
            assert_eq!(&io.sent[0][..5], &[0x13, 0x4a, 1, 0, 0]);
            assert_eq!(io.sent[0][19], 0x5e);
            assert_eq!(io.sent.len(), 1);
        }
        for (payload, code) in [
            (&[][..], "wireless_chunk"),
            (&[50, 1, 2][..], "wireless_chunk"),
            (&[101][..], "wireless_battery_unavailable"),
        ] {
            let mut io = Fake {
                replies: [frame(0x4a, 1, 0, 0, payload).to_vec()].into(),
                ..Fake::default()
            };
            assert_eq!(battery(&mut io).err().unwrap().code, code);
            assert_eq!(io.sent.len(), 1);
        }
    }

    #[test]
    fn volatile_color_sends_one_uniform_frame_without_config_writes_or_retries() {
        let color = protocol::Color([0, 255, 255]);
        let packet = preview_packet(color);
        assert_eq!(packet[..8], [0x13, 0x88, 1, 0, 0x23, 0, 255, 255]);
        assert_eq!(packet[8..19], [0; 11]);
        assert_eq!(packet[19], 0xbd);
        let mut c = config();
        c[9] = 1;
        c[10] = 21;
        let mut io = Fake {
            replies: responses(0x44, &c),
            ..Fake::default()
        };
        preview(&mut io, color).unwrap();
        assert_eq!(io.sent, [frame(0x44, 1, 0, 0, &[]), packet]);
        let mut io = Fake {
            replies: responses(0x44, &c),
            send_failure: Some(2),
            ..Fake::default()
        };
        assert_eq!(
            preview(&mut io, color).unwrap_err().code,
            "lighting_transfer_uncertain"
        );
        assert_eq!(io.sent.len(), 2);
        let mut io = fake();
        assert_eq!(
            preview(&mut io, color).unwrap_err().code,
            "unsupported_lighting_mode"
        );
        assert_eq!(io.sent.len(), 1);
    }

    #[test]
    fn wireless_noops_skip_snapshots_and_all_writes() {
        let request =
            protocol::LightingRequest::Brightness(protocol::Brightness::parse("5").unwrap());
        let plan = prepare(
            &request,
            &parse_config(&config()).unwrap(),
            &protocol::matrix_request(),
        )
        .unwrap();
        assert!(plan.no_op && plan.steps.is_empty());
        assert!(
            plan.write_packet(protocol::WriteStep::Configuration)
                .is_err()
        );
        let review = serde_json::json!({"schema_version":1,"command":"lighting_brightness","ok":true,"error":null,"brightness_plan":plan});
        let mut io = fake();
        io.replies.extend(responses(0x42, &[0; 378]));
        io.replies.extend(responses(0x42, &[0; 378]));
        io.replies.extend(responses(0x44, &config()));
        let result = crate::static_write::execute(
            &request,
            Some(&review),
            |kind| read_report(&mut io, kind),
            |_, _| panic!("no-op must not write"),
            |_| panic!("no-op must not snapshot"),
            || panic!("no-op must not enter write access validation"),
            crate::static_write::Target::Wireless,
        );
        assert!(result.error.is_none() && result.no_op);
        assert!(result.snapshot_path.is_none());
        assert_eq!(result.configuration_write, "skipped_unchanged");
        assert_eq!(result.configuration_readback, "verified");
        assert!(io.sent.iter().all(|p| matches!(p[1], 0x42 | 0x44)));
    }

    #[test]
    fn writes_require_matching_acks_and_stop_at_first_uncertain_fragment() {
        let plan = plan();
        let frames = packets(4, &plan.configuration);
        for failure in [
            "", "timeout", "index", "count", "length", "checksum", "reject", "send",
        ] {
            let mut io = Fake {
                replies: frames.iter().map(|p| p.to_vec()).collect(),
                ..Fake::default()
            };
            let p = &mut io.replies[1];
            match failure {
                "timeout" => io.replies.truncate(1),
                "index" => {
                    p[3] = 0;
                    fix_checksum(p);
                }
                "count" => {
                    p[2] = 1;
                    fix_checksum(p);
                }
                "length" => {
                    p[4] = 0;
                    fix_checksum(p);
                }
                "checksum" => p[19] ^= 1,
                "reject" => {
                    p[2] |= 0x80;
                    fix_checksum(p);
                }
                "send" => io.send_failure = Some(2),
                _ => {}
            }
            let result = write_step(&mut io, &plan, protocol::WriteStep::Configuration);
            assert_eq!(result.is_ok(), failure.is_empty(), "{failure}");
            assert_eq!(
                io.sent.len(),
                if failure.is_empty() { 10 } else { 2 },
                "{failure}"
            );
            assert!(io.sent.iter().all(|p| p[1] == 4));
        }
        assert!(write_step(&mut Fake::default(), &plan, protocol::WriteStep::Matrix).is_err());
    }

    #[test]
    fn wireless_self_defined_changes_only_the_selectors() {
        let mut original = config();
        original[94] = 0xff; // The wired brightness offset is not valid here.
        let request = protocol::LightingRequest::Effect(protocol::Effect::from_id(21).unwrap());
        let matrix = protocol::matrix_request();
        let plan = prepare(&request, &parse_config(&original).unwrap(), &matrix).unwrap();
        original[9..11].copy_from_slice(&protocol::PER_KEY_MODE);
        assert_eq!(plan.configuration.as_slice(), original);
        assert_eq!(plan.brightness, None);
        assert!(plan.matrix_diff.is_empty());
        assert_eq!(plan.steps.len(), 10);
        assert!(plan.steps.iter().all(|p| p.command == 0x04));
        assert!(
            prepare(&request, &parse_config(&original).unwrap(), &matrix)
                .unwrap()
                .no_op
        );
    }

    #[test]
    fn wireless_fn_keymap_checks_the_layer_on_each_fragment() {
        let payload = [0xa8; protocol::KEYMAP_LEN];
        let replies = payload
            .chunks(CHUNK)
            .enumerate()
            .map(|(index, data)| frame(0x41, 36, index as u8, 0x10, data).to_vec())
            .collect();
        let mut io = Fake {
            replies,
            ..Fake::default()
        };
        assert_eq!(
            read(&mut io, Read::Keymap(protocol::Layer::Fn)).unwrap(),
            payload
        );
        assert_eq!(io.sent, [frame(0x41, 1, 0, 0x10, &[])]);
        let mut io = Fake {
            replies: responses(0x41, &payload),
            ..Fake::default()
        };
        assert_eq!(
            read(&mut io, Read::Keymap(protocol::Layer::Fn))
                .unwrap_err()
                .code,
            "wireless_chunk"
        );
    }

    #[test]
    fn wireless_static_key_writes_only_the_reviewed_matrix_and_checks_readback() {
        let native = config();
        let mut original = native.clone();
        original[9..11].copy_from_slice(&protocol::PER_KEY_MODE);
        let matrix = protocol::matrix_request();
        let request = protocol::LightingRequest::StaticKey(12, protocol::Color([1, 2, 3]));
        assert_eq!(
            prepare(&request, &parse_config(&native).unwrap(), &matrix)
                .unwrap_err()
                .code,
            "unsupported_lighting_mode"
        );
        let plan = prepare(&request, &parse_config(&original).unwrap(), &matrix).unwrap();
        let mut expected = [0; 378];
        for (offset, value) in [(12, 1), (138, 2), (264, 3)] {
            expected[offset] = value;
        }
        let review = serde_json::json!({
            "schema_version": 1, "command": "lighting_static", "ok": true,
            "error": null, "static_plan": plan,
        });

        for (before, can_write) in [(&native, false), (&original, true)] {
            let mut replies = responses(0x44, before);
            replies.extend(responses(0x42, &[0; 378]));
            if can_write {
                replies.extend(responses(0x02, &expected));
                replies.extend(responses(0x42, &expected));
                replies.extend(responses(0x44, before));
            }
            let io = RefCell::new(Fake {
                replies,
                ..Fake::default()
            });
            let saved = std::cell::Cell::new(false);
            let result = crate::static_write::execute(
                &request,
                Some(&review),
                |kind| read_report(&mut *io.borrow_mut(), kind),
                |plan, step| {
                    assert!(saved.get());
                    write_step(&mut *io.borrow_mut(), plan, step)
                },
                |_| {
                    saved.set(true);
                    Ok("/synthetic/snapshot.json".into())
                },
                || Ok(()),
                crate::static_write::Target::Wireless,
            );
            let io = io.into_inner();
            if !can_write {
                assert_eq!(result.error.unwrap().code, "unsupported_lighting_mode");
                assert!(!saved.get());
                assert_eq!(
                    io.sent.iter().map(|p| p[1]).collect::<Vec<_>>(),
                    [0x44, 0x42]
                );
                continue;
            }
            assert!(result.error.is_none());
            assert_eq!(result.matrix_write, "accepted");
            assert_eq!(result.matrix_readback, "verified");
            assert_eq!(result.configuration_write, "skipped_unchanged");
            assert_eq!(result.configuration_readback, "verified");
            assert_eq!(io.sent.len(), 31);
            assert_eq!(plan.steps.len(), 27);
            assert_eq!(io.sent[2..29], packets(0x02, &expected));
            assert!(io.sent.iter().all(|p| matches!(p[1], 0x02 | 0x42 | 0x44)));
        }
    }

    #[test]
    fn wireless_execution_reuses_snapshots_exact_readbacks_and_stale_state_checks() {
        let plan = plan();
        let request =
            protocol::LightingRequest::Brightness(protocol::Brightness::parse("4").unwrap());
        for case in [
            "",
            "no_review",
            "stale",
            "wired_review",
            "win_lock_changed",
            "snapshot",
            "ack",
            "readback",
        ] {
            let mut original = config();
            if case == "stale" {
                original[14] ^= 1;
            }
            let mut io = Fake {
                replies: responses(0x44, &original),
                ..Fake::default()
            };
            io.replies.extend(responses(0x42, &[0; 378]));
            let mut latest = original;
            if case == "win_lock_changed" {
                latest[15] ^= 1;
            }
            io.replies.extend(responses(0x44, &latest));
            let frames = packets(4, &plan.configuration);
            io.replies.extend(frames.iter().map(|p| p.to_vec()));
            if case == "ack" {
                io.send_failure = Some(5);
            }
            io.replies.extend(responses(0x42, &[0; 378]));
            let mut after = plan.configuration;
            if case == "readback" {
                after[14] ^= 1;
            }
            io.replies.extend(responses(0x44, &after));
            let io = RefCell::new(io);
            let mut review = serde_json::json!({"schema_version":1,"ok":true,"error":null,"command":"lighting_brightness","brightness_plan":plan});
            if case == "wired_review" {
                review["brightness_plan"]
                    .as_object_mut()
                    .unwrap()
                    .remove("transport");
            }
            let saved = std::cell::Cell::new(false);
            let result = crate::static_write::execute(
                &request,
                (case != "no_review").then_some(&review),
                |kind| read_report(&mut *io.borrow_mut(), kind),
                |plan, step| {
                    assert!(saved.get());
                    write_step(&mut *io.borrow_mut(), plan, step)
                },
                |_| {
                    if case == "snapshot" {
                        return Err(Error::new("snapshot_failed", "Synthetic snapshot failure"));
                    }
                    saved.set(true);
                    Ok("/synthetic/snapshot.json".into())
                },
                || Ok(()),
                crate::static_write::Target::Wireless,
            );
            assert_eq!(
                result.error.is_none(),
                matches!(case, "" | "no_review"),
                "{case}"
            );
            assert!(result.model.is_none());
            assert!(!result.hardware_verified && !result.visual_verified);
            let writes = io.borrow().sent.iter().filter(|p| p[1] == 4).count();
            if case == "win_lock_changed" {
                assert_eq!(result.error.unwrap().code, "configuration_changed");
                assert_eq!(writes, 0);
            } else if matches!(case, "stale" | "wired_review" | "snapshot") {
                assert_eq!(writes, 0);
            } else if case == "ack" {
                assert_eq!(writes, 2);
                assert_eq!(result.configuration_write, "uncertain");
            } else {
                assert_eq!(writes, 10);
                assert_eq!(result.matrix_readback, "verified");
            }
        }
    }
}
