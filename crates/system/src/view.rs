use meta_shell_system::SystemSnapshot;
use serde_json::{json, Value};

pub struct FlagsState {
    pub notifications: u32,
    pub microphone: bool,
}

pub fn build(sys: &SystemSnapshot, fresh: bool, flags: &FlagsState, now_ms: i64) -> Value {
    let metric = |available: bool, value: f32| {
        json!({
            "available": fresh && available,
            "value": value,
        })
    };
    let network_available = fresh && sys.network.available;
    json!({
        "version": 1,
        "updated_ms": now_ms,
        "metrics": {
            "cpu": metric(sys.cpu.available, sys.cpu.percent),
            "memory": metric(sys.memory.available, sys.memory.percent),
            "battery": metric(sys.battery.available, sys.battery.percent),
            "temperature": metric(sys.temperature.available, sys.temperature.celsius),
        },
        "network": {
            "available": network_available,
            "connected": network_available && sys.network.connected,
            "kind": sys.network.kind,
        },
        "flags": {
            "microphone": flags.microphone,
            "notifications": flags.notifications > 0,
            "volume": fresh && sys.volume.available && !sys.volume.muted && sys.volume.percent > 0.0,
        },
    })
}
