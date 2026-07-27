#!/usr/bin/env node
// Deterministic failing command for probe P5: writes an identifiable line to each stream and
// exits with a known non-zero code, so the captured payload can be diffed field-for-field
// against the successful-command fixture to see whether ANY exit/error signal is carried.
//
// usage: node fail.js [exit-code]

const code = parseInt(process.argv[2] ?? "3", 10);
process.stdout.write("P5-STDOUT-LINE\n");
process.stderr.write("P5-STDERR-LINE: deliberate failure for probe P5\n");
process.exit(code);
