import HarmoniosSimulatorAbility from '../simulatorability/HarmoniosSimulatorAbility';

/**
 * Main launcher entry for 果易通 (`fun.oboard.harmonios`).
 * Directly opens the full iOS Simulator (`pages/SimulatorRunner`) with the exact same
 * immersive / full-screen / edge anti-mistouch window setup as `HarmoniosSimulatorAbility`.
 * Existing single-app window projection code (`pages/Index`, `pages/AppRunner`,
 * `HarmoniosSpecifiedAbility`) is kept intact in the repository.
 */
export default class HarmoniosAbility extends HarmoniosSimulatorAbility {
}
