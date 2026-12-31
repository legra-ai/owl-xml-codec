import java.io.*;
import java.util.*;
import org.semanticweb.owlapi.apibinding.OWLManager;
import org.semanticweb.owlapi.formats.OWLXMLDocumentFormat;
import org.semanticweb.owlapi.formats.PrefixDocumentFormat;
import org.semanticweb.owlapi.io.StreamDocumentSource;
import org.semanticweb.owlapi.model.*;

/** Prints what the OWL API reads in OWL/XML files, as if each came from http://example.com/shop. */
public class ReadCases {
    /** The same call in all versions, which have these methods in different interfaces. */
    @SuppressWarnings("unchecked")
    static <T> Collection<T> list(OWLOntology o, String method) throws Exception {
        for (Class<?> c : new Class<?>[] {OWLOntology.class, OWLAxiomCollection.class})
            try { return (Collection<T>) c.getMethod(method).invoke(o); } catch (NoSuchMethodException e) { }
        throw new NoSuchMethodException(method);
    }

    static Object format(OWLOntologyManager m, OWLOntology o) throws Exception {
        try { return OWLOntologyManager.class.getMethod("getOntologyFormat", OWLOntology.class).invoke(m, o); }
        catch (NoSuchMethodException e) { return OWLOntology.class.getMethod("getFormat").invoke(o); }
    }

    public static void main(String[] files) throws Exception {
        PrintStream out = new PrintStream(System.out, true, "UTF-8");
        for (String name : files) {
            File file = new File(name);
            out.println("== " + file.getName());
            try (InputStream in = new FileInputStream(file)) {
                OWLOntologyManager m = OWLManager.createOWLOntologyManager();
                OWLOntologyLoaderConfiguration c = new OWLOntologyLoaderConfiguration()
                    .setMissingImportHandlingStrategy(MissingImportHandlingStrategy.SILENT)
                    .setFollowRedirects(false);
                m.getIRIMappers().add((OWLOntologyIRIMapper) iri -> IRI.create("file:/nowhere"));
                OWLOntology o = m.loadOntologyFromOntologyDocument(new StreamDocumentSource(in,
                    IRI.create("http://example.com/shop"), new OWLXMLDocumentFormat(), null), c);
                TreeSet<String> lines = new TreeSet<>();
                lines.add("ID " + o.getOntologyID());
                for (OWLImportsDeclaration i : ReadCases.<OWLImportsDeclaration>list(o, "getImportsDeclarations"))
                    lines.add("Import <" + i.getIRI() + ">");
                for (OWLAxiom a : ReadCases.<OWLAxiom>list(o, "getAxioms")) lines.add(a.toString());
                Map<String, String> prefixes = ((PrefixManager) format(m, o)).getPrefixName2PrefixMap();
                for (Map.Entry<String, String> e : prefixes.entrySet())
                    if (!e.getValue().contains(":")) lines.add("Prefix " + e.getKey() + "=<" + e.getValue() + ">");
                for (String l : lines) out.println(l);
            } catch (Throwable e) {
                out.println("ERROR " + e.getClass().getSimpleName());
                for (String l : String.valueOf(e.getMessage()).split("\n")) System.err.println(name + ": " + l);
            }
        }
    }
}
