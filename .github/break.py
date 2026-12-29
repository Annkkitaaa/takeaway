def ed(name, *changes):
    path = "src/product/local/" + name
    text = open(path).read()
    for old, new in changes:
        assert old in text, (name, old)
        text = text.replace(old, new, 1)
    open(path, "w").write(text)


ed("granola/replies.rs",
   ("if counted == Some(false)\n        || attribute", "if attribute"),
   ("""if empty || attribute(&attributes, "status").as_deref() == Some("empty")""", "if empty"),
   (""".split(" from ").next()""", """.split(" at ").next()"""),
   ("total.checked_mul(60)", "total.checked_mul(1)"))
ed("granola.rs",
   (".filter(|id| !here.contains(*id))", ".filter(|_| true)"),
   ("totals.errors += (ids.len() - records.len()) as i64;", ""),
   ("        Ok(false)\n    }\n\n    /// Every meeting", "        Ok(true)\n    }\n\n    /// Every meeting"),
   ("return Ok(Outcome::Stopped)", "return Ok(Outcome::FreePlan)"),
   (""""UTC" | "GMT" | "Z" => 0""", """"UTC" | "GMT" | "Z" => 1"""),
   ("""value["id"] == id""", """value["id"].is_number() && id > 0"""))
ed("bring_view.rs",
   ("    result.errors == 0\n", "    result.errors >= 0\n"),
   (".filter(|provider| !has_card(provider))", ".filter(|provider| !provider.id.is_empty())"),
   ('"One more step"', '"Sign in to Granola"'))
ed("imports.rs",
   ("SELECT MIN(CAST", "SELECT MAX(CAST"),
   ("MAX(started_at) AS latest", "started_at AS latest"),
   (" GROUP BY source_root ORDER", " ORDER"))
