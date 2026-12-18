# Processed event example

From a CLI checkout, run the example on the supplied synthetic hits.

```sh
opentp coverage --root tests/data/silver/plan \
  --cli-config tests/data/silver/coverage.example.yaml
opentp serve --root tests/data/silver/plan \
  --cli-config tests/data/silver/coverage.example.yaml --coverage sample
```

The settings file maps each record's `platform` to a plan target. Of 16 lines,
one has a duplicate JSON key and two cannot select a target. Of the 13
evaluated hits, eight are valid, two are invalid, one has only incomplete
validation, one is ambiguous and one is unknown. Two valid hits only match
historical versions. One current match belongs to an inactive key.

The five eligible current hits cover **3 of 6** active keys and **4 of 9**
active event-target pairs. Only one of the five uncovered pairs was never
recognized. The other four need attention even though they have traffic.

[Expected counters](expected.json) are checked for a named file, stdin,
and a real broker. The [four-partition trace](kafka-trace.json) also
exercises checkpoint cuts independently of a broker. A typed warehouse
cannot preserve a duplicate key. Its fixture omits the malformed line
and checks the same attribution on the 15 remaining records.
