package com.agentsanywhere.app.feature.sessiondetail

import com.agentsanywhere.app.feature.cache.hotStringBytes
import com.agentsanywhere.app.feature.files.normalizeSpacedLinkDestinations
import java.util.UUID
import org.commonmark.Extension
import org.commonmark.ext.autolink.AutolinkExtension
import org.commonmark.ext.gfm.strikethrough.StrikethroughExtension
import org.commonmark.ext.gfm.tables.TablesExtension
import org.commonmark.ext.task.list.items.TaskListItemsExtension
import org.commonmark.node.Code
import org.commonmark.node.FencedCodeBlock
import org.commonmark.node.HtmlBlock
import org.commonmark.node.HtmlInline
import org.commonmark.node.Image
import org.commonmark.node.IndentedCodeBlock
import org.commonmark.node.Link
import org.commonmark.node.Node
import org.commonmark.node.Text
import org.commonmark.parser.Parser

private val TableDelimiterCellRegex = Regex(""":?-{1,}:?""")
private val MathExtractionRegex = Regex(
    pattern = """(?m:^[ ]{0,3}(`{3,}|~{3,})[^\n]*\n(?s:.*?)(?:^[ ]{0,3}\1[ \t]*(?:\n|$)|\z))|(`+)(?s:.*?)\2(?!`)|\]\([^\n]*\)|\\\\|\\\$|(\$\$(?s:.+?)\$\$)|(\\\[(?s:.+?)\\\])|(\\\([^\n]+?\\\))|(\$(?!\$|\s)(?:\\.|[^$\n])*?[^\s\\]\$(?!\d)|\$[^\s$\\]\$(?!\d))""",
)

private val markdownParser = Parser.builder()
    .extensions(
        listOf<Extension>(
            AutolinkExtension.create(),
            StrikethroughExtension.create(),
            TablesExtension.create(),
            TaskListItemsExtension.create(),
        ),
    )
    .build()

/** CommonMark nodes are owned by this parse result and only read by the renderer. */
internal data class ParsedSessionMarkdown(val mathSource: MarkdownMathSource, val blocks: List<Node>) {
    fun retainedBytes(input: String, stopAfter: Long): Long {
        var bytes = 192L + hotStringBytes(input) + mathSource.retainedBytes() + 8L * blocks.size
        // Walk the linked tree without recursion, a temporary collection or serialization.
        var node = blocks.firstOrNull()
        while (node != null && bytes <= stopAfter) {
            bytes += 96L + when (node) {
                is Text -> hotStringBytes(node.literal)
                is Code -> hotStringBytes(node.literal)
                is FencedCodeBlock -> hotStringBytes(node.info) + hotStringBytes(node.literal)
                is IndentedCodeBlock -> hotStringBytes(node.literal)
                is HtmlBlock -> hotStringBytes(node.literal)
                is HtmlInline -> hotStringBytes(node.literal)
                is Link -> hotStringBytes(node.destination) + hotStringBytes(node.title)
                is Image -> hotStringBytes(node.destination) + hotStringBytes(node.title)
                else -> 0L
            }
            var cursor: Node? = node
            node = node.firstChild
            if (node == null) {
                while (cursor != null && cursor.next == null) cursor = cursor.parent
                node = cursor?.next
            }
        }
        return bytes
    }
}

internal fun parseSessionMarkdown(text: String): ParsedSessionMarkdown {
    val raw = normalizeSpacedLinkDestinations(text.ifBlank { "_(no content)_" })
    val mathSource = MarkdownMathSource.parse(raw)
    val document = markdownParser.parse(normalizeMarkdownTables(mathSource.markdown))
    val blocks = ArrayList<Node>()
    var child = document.firstChild
    while (child != null) {
        blocks.add(child)
        child = child.next
    }
    return ParsedSessionMarkdown(mathSource, blocks)
}

private fun normalizeMarkdownTables(markdown: String): String {
    if (!markdown.contains('|')) return markdown

    val lines = markdown.lines()
    if (lines.size < 2) return markdown

    val normalized = mutableListOf<String>()
    var inFence = false

    lines.forEachIndexed { index, line ->
        if (
            !inFence &&
            index + 1 < lines.size &&
            isPotentialTableHeaderRow(line) &&
            isTableDelimiterRow(lines[index + 1]) &&
            normalized.lastOrNull()?.isNotBlank() == true
        ) {
            normalized += ""
        }

        normalized += line

        if (line.isMarkdownFenceBoundary()) {
            inFence = !inFence
        }
    }

    return normalized.joinToString("\n")
}

private fun isPotentialTableHeaderRow(line: String): Boolean {
    if (isTableDelimiterRow(line)) return false
    val cells = splitTableRowCells(line)
    return cells.size >= 2 && cells.any { it.trim().isNotEmpty() }
}

private fun isTableDelimiterRow(line: String): Boolean {
    val cells = splitTableRowCells(line)
    return cells.size >= 2 && cells.all { it.trim().matches(TableDelimiterCellRegex) }
}

private fun splitTableRowCells(line: String): List<String> {
    val trimmed = line.trim().trim('|')
    if (trimmed.isBlank()) return emptyList()
    return trimmed.split('|')
}

private fun String.isMarkdownFenceBoundary(): Boolean {
    val trimmed = trimStart()
    return trimmed.startsWith("```") || trimmed.startsWith("~~~")
}

internal enum class MathDisplayStyle {
    Inline,
    Block,
}

internal data class MathExpression(
    val token: String,
    val tex: String,
    val source: String,
    val displayStyle: MathDisplayStyle,
)

internal class MarkdownMathSource private constructor(
    val markdown: String,
    private val expressionsByToken: Map<String, MathExpression>,
    private val tokenRegex: Regex?,
) {
    val hasMath: Boolean get() = expressionsByToken.isNotEmpty()

    fun retainedBytes(): Long {
        var bytes = 128L + hotStringBytes(markdown)
        for (expression in expressionsByToken.values) {
            bytes += 96L + hotStringBytes(expression.token) + hotStringBytes(expression.tex) + hotStringBytes(expression.source)
        }
        return bytes
    }

    fun expressionForToken(text: String): MathExpression? = expressionsByToken[text]

    fun restoreLiteral(text: String): String {
        val regex = tokenRegex ?: return text
        if (!text.contains("AAMATH")) return text
        return regex.replace(text) { match ->
            expressionsByToken[match.value]?.source ?: match.value
        }
    }

    sealed interface InlineSegment {
        data class Literal(val text: String) : InlineSegment
        data class Math(val expression: MathExpression) : InlineSegment
    }

    fun splitInlineSegments(text: String): List<InlineSegment> {
        val regex = tokenRegex ?: return listOf(InlineSegment.Literal(text))
        if (!text.contains("AAMATH")) return listOf(InlineSegment.Literal(text))
        val segments = mutableListOf<InlineSegment>()
        var cursor = 0
        for (match in regex.findAll(text)) {
            if (match.range.first > cursor) {
                segments += InlineSegment.Literal(text.substring(cursor, match.range.first))
            }
            val expr = expressionsByToken[match.value]
            if (expr != null) {
                segments += InlineSegment.Math(expr)
            } else {
                segments += InlineSegment.Literal(match.value)
            }
            cursor = match.range.last + 1
        }
        if (cursor < text.length) {
            segments += InlineSegment.Literal(text.substring(cursor))
        }
        return segments
    }

    companion object {
        fun parse(markdown: String): MarkdownMathSource {
            if (!mayContainMath(markdown)) {
                return MarkdownMathSource(markdown, emptyMap(), null)
            }
            val nonce = UUID.randomUUID().toString().replace("-", "").uppercase()
            val expressions = LinkedHashMap<String, MathExpression>()
            var index = 0

            val rewritten = MathExtractionRegex.replace(markdown) { match ->
                val block = match.groups[3]?.value
                val bracket = match.groups[4]?.value
                val paren = match.groups[5]?.value
                val inline = match.groups[6]?.value

                val extracted: Triple<String, String, MathDisplayStyle>? = when {
                    block != null -> {
                        val body = block.removePrefix("$$").removeSuffix("$$").trim()
                        if (body.isNotEmpty()) Triple(body, block, MathDisplayStyle.Block) else null
                    }
                    bracket != null -> {
                        val body = bracket.removePrefix("\\[").removeSuffix("\\]").trim()
                        if (body.isNotEmpty()) Triple(body, bracket, MathDisplayStyle.Block) else null
                    }
                    paren != null -> {
                        val body = paren.removePrefix("\\(").removeSuffix("\\)").trim()
                        if (body.isNotEmpty()) Triple(body, paren, MathDisplayStyle.Inline) else null
                    }
                    inline != null -> {
                        val body = inline.removePrefix("$").removeSuffix("$").trim()
                        if (body.isNotEmpty()) Triple(body, inline, MathDisplayStyle.Inline) else null
                    }
                    else -> null
                }

                if (extracted == null) {
                    match.value
                } else {
                    val token = "AAMATH${nonce}X${index++}Z"
                    expressions[token] = MathExpression(
                        token = token,
                        tex = extracted.first,
                        source = extracted.second,
                        displayStyle = extracted.third,
                    )
                    token
                }
            }

            if (expressions.isEmpty()) {
                return MarkdownMathSource(markdown, emptyMap(), null)
            }
            val tokenRegex = Regex("AAMATH${Regex.escape(nonce)}X\\d+Z")
            return MarkdownMathSource(rewritten, expressions, tokenRegex)
        }

        private fun mayContainMath(markdown: String): Boolean {
            return markdown.contains('$') || markdown.contains("\\(") || markdown.contains("\\[")
        }
    }
}
