# What the OWL API reads

`<version>.txt` has what that version of the [OWL API](https://github.com/owlcs/owlapi) reads in
each `.owx` file here: the axioms, the imports, the address of the ontology and the prefixes with a
relative namespace, as its own `toString` writes them, sorted.

The files that start with `written-` were written by version 5.5.1 itself. Each has the class
`Teapot`, whose IRI is the address of the ontology with something after it. The other files were
written by hand.

Versions 4.5.29, 5.1.20 and 5.5.1 come from Maven Central (`owlapi-distribution`) and ran on Java 17
on 2026-12-29.
