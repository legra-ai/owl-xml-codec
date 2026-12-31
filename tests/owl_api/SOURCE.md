# What the OWL API reads

`<version>.txt` has what that version of the [OWL API](https://github.com/owlcs/owlapi) reads in
each `.owx` file here: the axioms, the imports, the address of the ontology and the prefixes with a
relative namespace, as its own `toString` writes them, sorted.

The files that start with `written-` were written by version 5.5.1 itself. Each has the class
`Teapot`, whose IRI is the address of the ontology with something after it. The other files were
written by hand.

`ERROR` stands for a file that the OWL API refuses.

[`ReadCases.java`](ReadCases.java) made the results. It gives each file the address
`http://example.com/shop`, which counts for the files without `xml:base`. To repeat it, put
`owlapi-distribution` of the version, with what it depends on, in the folder `jars`. Maven Central
has them. Then run this here:

```sh
javac -d classes -cp "jars/*" ReadCases.java
java -cp "classes:jars/*" ReadCases *.owx > 5.5.1.txt
```

Versions 4.5.29, 5.1.20 and 5.5.1 ran on Java 27 on 2026-12-31. 5.1.20 and 5.5.1 give the same
results. 4.5.29 differs in three ways:

- it puts `urn:absolute:` before a relative or empty `ontologyIRI` or `versionIRI`;
- it writes plain text without its type `xsd:string`;
- it has other labels for anonymous individuals.
