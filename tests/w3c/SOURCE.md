# OWL 2 Primer fixture

This software includes material copied from or derived from the [OWL 2 Web
Ontology Language Primer (Second Edition), 11 December 2012, section 13](https://www.w3.org/TR/2012/REC-owl2-primer-20121211/#Appendix:_The_Complete_Sample_Ontology).
Copyright © 2012 W3C® (MIT, ERCIM, Keio), All Rights Reserved.
[W3C document license](https://www.w3.org/copyright/document-license-2023/).

`primer-section-13.owl.xml` is the HTML-decoded OWL/XML example from section 13,
with trailing line whitespace removed and a single final newline. Its SHA-256
is `9fa696f19f745f7b5f42d552ca08acbf90dd4625ba6f9f2df1fddf4fd4151e97`.
The decoded sample before whitespace normalization has SHA-256
`507376e170a433da30daf3f701accddbc25ef34d5e597173c360492594157038`.

The qualification test removes the exact checked internal subset and expands
its two predefined namespace entities locally. It checks all 117 events
including the header, two prefixes, one import and 113 axioms, and checks the
counts of each syntactic axiom kind against the fixture's direct XML children.
It also checks the resolved key and verifies that the writer preserves every
event upon reparse. A companion test parses the unadapted fixture directly
and compares every event with the independently expanded input. Import IRIs
are observed without loading imports.
