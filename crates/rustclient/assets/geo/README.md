Country data of the server browser, embedded in the client. Both files are
built by `tools/geo/build_regions.py`, which describes their layout.

- `countries.bin.bz2`: IPv4 address ranges and their countries, rounded to /24.
  [IP Geolocation by DB-IP](https://db-ip.com), DB-IP Lite 2026-12,
  licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
- `flags.bin.bz2`: flags drawn from
  [flag-icons](https://github.com/lipis/flag-icons) 7.5.0,
  MIT License, Copyright (c) 2013 Panayiotis Lipiridis.
