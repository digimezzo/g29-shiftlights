//! UDP packet parsing. Port of `handlePacket` without any side effects.

use crate::game::{GameDef, PACKET_ID_CAR_TELEMETRY, PACKET_ID_LAP_DATA};

/// Packets shorter than this are ignored (same guard as the JS version).
pub const MIN_PACKET_LEN: usize = 100;
/// Player index above this (e.g. 255 when spectating) is ignored.
pub const MAX_PLAYER_INDEX: u8 = 21;
/// RPM readings outside 1..=MAX_RPM are treated as garbage.
pub const MAX_RPM: u16 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CarTelemetry {
    pub speed: u16,
    pub throttle: f32,
    pub steer: f32,
    pub brake: f32,
    pub gear: i8,
    pub rpm: u16,
    /// The game's own per-gear rev light percentage (0..=100).
    pub rev_lights_percent: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LapInfo {
    pub lap_number: u8,
    /// Distance into the current lap, in metres.
    pub distance: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    Telemetry(CarTelemetry),
    Lap(LapInfo),
}

/// Detects the game from the first valid packet and then parses with its layout.
#[derive(Debug, Default)]
pub struct Parser {
    game: Option<&'static GameDef>,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// The detected game, once a packet with a known format has been seen.
    pub fn game(&self) -> Option<&'static GameDef> {
        self.game
    }

    /// Forget the detected game (call when telemetry stops, so a new session re-detects).
    pub fn reset(&mut self) {
        self.game = None;
    }

    /// Returns `None` for packets we don't care about or that look invalid.
    pub fn parse(&mut self, msg: &[u8]) -> Option<Event> {
        if msg.len() < MIN_PACKET_LEN {
            return None;
        }

        if self.game.is_none() {
            self.game = Some(GameDef::for_format(u16_at(msg, 0)?)?);
        }
        let game = self.game?;

        let packet_id = u8_at(msg, game.header.packet_id)?;
        let player_index = u8_at(msg, game.header.player_index)?;
        if player_index > MAX_PLAYER_INDEX {
            return None;
        }
        let player = usize::from(player_index);

        match packet_id {
            PACKET_ID_LAP_DATA => {
                let l = &game.lap_data;
                let base = game.header.size + player * l.car_size;
                Some(Event::Lap(LapInfo {
                    distance: f32_at(msg, base + l.lap_distance)?,
                    lap_number: u8_at(msg, base + l.current_lap_num)?,
                }))
            }
            PACKET_ID_CAR_TELEMETRY => {
                let t = &game.telemetry;
                let base = game.header.size + player * t.car_size;

                let rpm = u16_at(msg, base + t.rpm)?;
                if rpm == 0 || rpm > MAX_RPM {
                    return None;
                }
                Some(Event::Telemetry(CarTelemetry {
                    speed: u16_at(msg, base + t.speed)?,
                    throttle: f32_at(msg, base + t.throttle)?,
                    steer: f32_at(msg, base + t.steer)?,
                    brake: f32_at(msg, base + t.brake)?,
                    gear: u8_at(msg, base + t.gear)? as i8,
                    rpm,
                    rev_lights_percent: u8_at(msg, base + t.rev_lights)?,
                }))
            }
            _ => None,
        }
    }
}

// Bounds-checked little-endian readers (a short packet gives None, never a panic).

fn u8_at(b: &[u8], o: usize) -> Option<u8> {
    b.get(o).copied()
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}

fn f32_at(b: &[u8], o: usize) -> Option<f32> {
    Some(f32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{F1_22, F1_25};

    fn packet(game: &GameDef, packet_id: u8, player: u8) -> Vec<u8> {
        let mut p = vec![0u8; 1500];
        p[0..2].copy_from_slice(&game.packet_format.to_le_bytes());
        p[game.header.packet_id] = packet_id;
        p[game.header.player_index] = player;
        p
    }

    fn put_u16(p: &mut [u8], o: usize, v: u16) {
        p[o..o + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn put_f32(p: &mut [u8], o: usize, v: f32) {
        p[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn telemetry_packet(game: &GameDef, player: u8, rpm: u16) -> Vec<u8> {
        let mut p = packet(game, PACKET_ID_CAR_TELEMETRY, player);
        let t = &game.telemetry;
        let base = game.header.size + usize::from(player) * t.car_size;
        put_u16(&mut p, base + t.speed, 287);
        put_f32(&mut p, base + t.throttle, 0.75);
        put_f32(&mut p, base + t.steer, -0.25);
        put_f32(&mut p, base + t.brake, 0.5);
        p[base + t.gear] = 6;
        put_u16(&mut p, base + t.rpm, rpm);
        p[base + t.rev_lights] = 88;
        p
    }

    fn lap_packet(game: &GameDef, player: u8, lap: u8, distance: f32) -> Vec<u8> {
        let mut p = packet(game, PACKET_ID_LAP_DATA, player);
        let l = &game.lap_data;
        let base = game.header.size + usize::from(player) * l.car_size;
        put_f32(&mut p, base + l.lap_distance, distance);
        p[base + l.current_lap_num] = lap;
        p
    }

    fn expected(rpm: u16) -> Event {
        Event::Telemetry(CarTelemetry {
            speed: 287,
            throttle: 0.75,
            steer: -0.25,
            brake: 0.5,
            gear: 6,
            rpm,
            rev_lights_percent: 88,
        })
    }

    #[test]
    fn parses_telemetry_for_both_games_and_any_player() {
        for game in [&F1_22, &F1_25] {
            for player in [0u8, 3, 21] {
                let mut parser = Parser::new();
                let ev = parser.parse(&telemetry_packet(game, player, 11_500));
                assert_eq!(ev, Some(expected(11_500)), "{} player {}", game.name, player);
                assert_eq!(parser.game().unwrap().name, game.name);
            }
        }
    }

    #[test]
    fn parses_lap_data_for_both_games() {
        for game in [&F1_22, &F1_25] {
            let mut parser = Parser::new();
            let ev = parser.parse(&lap_packet(game, 5, 3, 1234.5));
            assert_eq!(ev, Some(Event::Lap(LapInfo { lap_number: 3, distance: 1234.5 })));
        }
    }

    #[test]
    fn negative_gear_is_reverse() {
        let mut p = telemetry_packet(&F1_25, 0, 5000);
        p[F1_25.header.size + F1_25.telemetry.gear] = 0xFF;
        match Parser::new().parse(&p) {
            Some(Event::Telemetry(t)) => assert_eq!(t.gear, -1),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn ignores_short_packets() {
        let mut parser = Parser::new();
        assert_eq!(parser.parse(&[0u8; 99]), None);
        assert_eq!(parser.parse(&[]), None);
        assert!(parser.game().is_none());
    }

    #[test]
    fn ignores_unknown_format_and_stays_undetected() {
        let mut p = telemetry_packet(&F1_22, 0, 9000);
        p[0..2].copy_from_slice(&2023u16.to_le_bytes());
        let mut parser = Parser::new();
        assert_eq!(parser.parse(&p), None);
        assert!(parser.game().is_none());
    }

    #[test]
    fn ignores_invalid_player_index() {
        for idx in [22u8, 255] {
            // Build a valid packet for player 0, then point the header at a bad index.
            let mut p = telemetry_packet(&F1_22, 0, 9000);
            p[F1_22.header.player_index] = idx;
            assert_eq!(Parser::new().parse(&p), None, "player index {idx}");
        }
    }

    #[test]
    fn ignores_garbage_rpm() {
        let mut parser = Parser::new();
        assert_eq!(parser.parse(&telemetry_packet(&F1_22, 0, 0)), None);
        assert_eq!(parser.parse(&telemetry_packet(&F1_22, 0, 20_001)), None);
        assert!(parser.parse(&telemetry_packet(&F1_22, 0, 20_000)).is_some());
    }

    #[test]
    fn ignores_other_packet_types() {
        assert_eq!(Parser::new().parse(&packet(&F1_25, 1, 0)), None);
    }

    #[test]
    fn packet_too_short_for_its_own_layout_is_none_not_panic() {
        // 120 bytes passes the length guard but player 21 is far beyond the end.
        let mut p = telemetry_packet(&F1_25, 0, 9000);
        p.truncate(120);
        p[F1_25.header.player_index] = 21;
        assert_eq!(Parser::new().parse(&p), None);
    }

    #[test]
    fn detection_sticks_until_reset() {
        let mut parser = Parser::new();
        parser.parse(&telemetry_packet(&F1_22, 0, 9000));
        assert_eq!(parser.game().unwrap().packet_format, 2022);

        // An F1 25 packet is not re-detected while a game is locked in.
        assert_eq!(parser.game().unwrap().name, "F1 22");

        parser.reset();
        assert!(parser.game().is_none());
        parser.parse(&telemetry_packet(&F1_25, 0, 9000));
        assert_eq!(parser.game().unwrap().name, "F1 25");
    }
}
