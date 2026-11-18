# DualGuestAcceptance

Two real UIKit apps test independent timers, BSD HTTP and button actions in one
Harmony host process. Keep old frozen inputs when changing fixture appearance.
A style variant is a new guest input, even when its bundle ID stays the same.

`build.py` defaults to `filled`: a real UIKit filled button configuration with
Large corners. `--button-style legacy` selects the original white UIView
background appearance; `--button-style glass` requests UIKit's Glass factory.
Glass is experimental: selecting the factory does not certify background blur,
refraction or native parity. `--glass-pattern` adds diagnostic stripes only.
Compiling `Guest.m` directly without macros retains legacy appearance.

Each build saves its Guest.m/build.py snapshots and compiler arguments. Build
into a new directory and stage with an explicit recovery location:

```sh
python3 probes/DualGuestAcceptance/build.py --button-style filled --output <new-inputs>
python3 probes/DualGuestAcceptance/stage_inputs.py --input <new-inputs> --backup <new-backup>
```

The stager verifies IDs and executable hashes, saves generated targets and signed
HAPs with APFS clones, then replaces only the selected existing modules' target
and bundle files. `--tags A` stages only A. It does not duplicate sysroot/cache,
change the host bundle or install packages. Build each selected guest module
with `assembleHap --mode module -p module=<module>@default` using the documented
DevEco Node/JBR environment and `HARMONIOS_TOOLS_BINARY`. Do not use a full cache
rebuild for a fixture change. Maintain the 8 GiB disk reserve.

For byte-exact recovery use the frozen original target/HAP backups. Rebuilding
the `legacy` appearance from today's source is not a byte-exact old IPA restore.
The recovery locations and tested commands are in `docs/development-state.md`
and the linked daily experiments.

Verification stays separate:

- `observe_dualcounter.py`: same host, both real guest roots and background work.
- `verify_dualcounter_display.py`: live timer text, fresh receipts and new frames.
- `verify_dualcounter_input.py`: exact one-target increment and peer isolation.
- `verify_counter_button.py`: fixed button title OCR and actual corner pixels.
- `measure_counter_glass.py`: stripe edge spread, without full Glass acceptance.

Screenshot geometry is for the fixed phone/display scale in the experiment;
do not reuse its pixel thresholds for arbitrary apps. The inverted-title and
sharp-corner negative device captures must fail their corresponding gates.
