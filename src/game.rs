//! Per-game packet layouts. All values are byte offsets, as in the JS `GAMES` table.

pub const PACKET_ID_LAP_DATA: u8 = 2;
pub const PACKET_ID_CAR_TELEMETRY: u8 = 6;

/// Where the interesting header fields live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderLayout {
    /// Offset of the packet id byte.
    pub packet_id: usize,
    /// Offset of the player car index byte.
    pub player_index: usize,
    /// Total header size; per-car data starts here.
    pub size: usize,
}

/// Layout of one car's entry in the Car Telemetry packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TelemetryLayout {
    pub car_size: usize,
    pub speed: usize,
    pub throttle: usize,
    pub steer: usize,
    pub brake: usize,
    pub gear: usize,
    pub rpm: usize,
    pub rev_lights: usize,
}

/// Layout of one car's entry in the Lap Data packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LapLayout {
    pub car_size: usize,
    pub lap_distance: usize,
    pub current_lap_num: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct GameDef {
    pub name: &'static str,
    /// `packetFormat` (u16 at offset 0 of every packet), e.g. 2022.
    pub packet_format: u16,
    pub header: HeaderLayout,
    pub telemetry: TelemetryLayout,
    pub lap_data: LapLayout,
}

pub static F1_22: GameDef = GameDef {
    name: "F1 22",
    packet_format: 2022,
    header: HeaderLayout { packet_id: 5, player_index: 22, size: 24 },
    telemetry: TelemetryLayout {
        car_size: 60,
        speed: 0,
        throttle: 2,
        steer: 6,
        brake: 10,
        gear: 15,
        rpm: 16,
        rev_lights: 19,
    },
    lap_data: LapLayout { car_size: 43, lap_distance: 12, current_lap_num: 25 },
};

pub static F1_25: GameDef = GameDef {
    name: "F1 25",
    packet_format: 2025,
    header: HeaderLayout { packet_id: 6, player_index: 27, size: 29 },
    telemetry: TelemetryLayout {
        car_size: 60,
        speed: 0,
        throttle: 2,
        steer: 6,
        brake: 10,
        gear: 15,
        rpm: 16,
        rev_lights: 19,
    },
    lap_data: LapLayout { car_size: 57, lap_distance: 20, current_lap_num: 33 },
};

/// Every supported game. Add a new entry here to support another year.
pub static ALL_GAMES: &[&GameDef] = &[&F1_22, &F1_25];

impl GameDef {
    pub fn for_format(packet_format: u16) -> Option<&'static GameDef> {
        ALL_GAMES.iter().copied().find(|g| g.packet_format == packet_format)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_games_by_format() {
        assert_eq!(GameDef::for_format(2022).unwrap().name, "F1 22");
        assert_eq!(GameDef::for_format(2025).unwrap().name, "F1 25");
        assert!(GameDef::for_format(2023).is_none());
        assert!(GameDef::for_format(0).is_none());
    }
}
