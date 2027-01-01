Invented test data. Nothing here was measured, and no file comes from AutoEq or from anyone's
measurements: the curves and corrections of the five `made-up-*` headphones are written from
formulas by `tools/eq_fixtures.py`. The files keep the format AutoEq uses, with its column names and
frequency grid, because the parser is tested on it.

- `made-up-*.csv`: a measurement (`frequency,raw`)
- `made-up-*_ParametricEQ.txt`: a correction of ten filters
- `made-up-*_response.csv`: the gain of that correction, preamp included, at 48 kHz, computed by the
  script with the RBJ Audio EQ Cookbook formulas

To write them again, from the root of the repository: `python3 tools/eq_fixtures.py`. The same files
come out every time. The tests in `acceptance.rs` name some of the values, so change both together.

Licence: Apache-2.0, like the rest of the repository.
