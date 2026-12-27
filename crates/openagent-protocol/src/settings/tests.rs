use super::*;

#[test]
fn motion_preference_round_trips_and_defaults_to_full() -> Result<(), String> {
    let settings = AppSettings::default();
    assert_eq!(settings.motion, MotionPreference::Full);
    assert_eq!(settings.motion.label(), "Full");
    assert!(settings.motion.allows_loops());

    let mut reduced = settings.clone();
    reduced.motion = MotionPreference::Reduced;
    let json = serde_json::to_string(&reduced).map_err(|err| err.to_string())?;
    assert!(json.contains("\"motion\":\"reduced\""));
    let parsed: AppSettings = serde_json::from_str(&json).map_err(|err| err.to_string())?;
    assert_eq!(parsed.motion, MotionPreference::Reduced);
    assert_eq!(MotionPreference::Off.as_str(), "off");

    let legacy: AppSettings = serde_json::from_str("{}").map_err(|err| err.to_string())?;
    assert_eq!(legacy.motion, MotionPreference::Full);
    Ok(())
}
