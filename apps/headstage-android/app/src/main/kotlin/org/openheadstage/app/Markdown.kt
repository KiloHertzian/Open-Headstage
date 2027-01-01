package org.openheadstage.app

private val LINK = Regex("""\[([^\]]+)]\(([^)]+)\)""")
private val RULE = Regex("""\|?[\s:|-]*-[\s:|-]*""")

private fun inline(text: String) = text.replace(LINK, "$1 ($2)").replace("**", "").replace("`", "")

private fun cells(row: String) = row.trim().removePrefix("|").removeSuffix("|").split('|').map { inline(it.trim()) }

/**
 * A Markdown file as paragraphs that read well on a narrow screen: tables
 * become one block for each row, and no word is left out.
 */
fun markdownParagraphs(text: String): List<String> {
    val out = mutableListOf<String>()
    val part = mutableListOf<String>()
    var head: List<String>? = null

    fun flush() {
        if (part.isNotEmpty()) out.add(part.joinToString("\n"))
        part.clear()
    }
    val lines = text.lines()
    for ((i, line) in lines.withIndex()) {
        val trimmed = line.trim()
        if (trimmed.startsWith("|")) {
            val row = cells(trimmed)
            when {
                RULE.matches(trimmed) -> {}
                head == null && lines.getOrNull(i + 1)?.trim()?.let(RULE::matches) == true -> {
                    flush()
                    head = row
                }
                else -> {
                    flush()
                    out.add(
                        row.mapIndexed { n, cell ->
                            val label = head?.getOrNull(n)
                            if (n == 0 || label.isNullOrEmpty()) cell else "$label: $cell"
                        }.joinToString("\n"),
                    )
                }
            }
            continue
        }
        head = null
        when {
            trimmed.isEmpty() -> flush()
            trimmed.startsWith("#") -> {
                flush()
                out.add(inline(trimmed.trimStart('#').trim()))
            }
            // A list item starts a line of its own; a wrapped line carries on.
            trimmed.startsWith("- ") -> part.add(inline("• " + trimmed.removePrefix("- ")))
            // Indented blocks, such as a licence text, stay as they are.
            line.startsWith("    ") -> part.add(trimmed)
            part.isEmpty() -> part.add(inline(trimmed))
            lines.getOrNull(i - 1)?.startsWith("    ") == true -> part.add(inline(trimmed))
            else -> part[part.lastIndex] = part.last() + " " + inline(trimmed)
        }
    }
    flush()
    return out
}
