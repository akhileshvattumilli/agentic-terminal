| Command | Mean [ms] | Min [ms] | Max [ms] | Relative |
|:---|---:|---:|---:|---:|
| `bash -c 'exit 0' (wrapper floor)` | 79.3 ± 15.5 | 64.7 | 133.9 | 1.65 ± 0.46 |
| `mfd exec -- git --version (rewrite exec path)` | 72.8 ± 7.2 | 61.8 | 90.5 | 1.51 ± 0.34 |
| `git --version (raw)` | 48.1 ± 9.5 | 38.2 | 75.9 | 1.00 |
