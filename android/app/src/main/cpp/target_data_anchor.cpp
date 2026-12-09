// Ensures a .data output section exists for packed_target.ld (INSERT BEFORE .data)
// when Android NDK builds with -fdata-sections.
extern "C" __attribute__((used, section(".data"))) int hm_target_data_anchor = 1;
