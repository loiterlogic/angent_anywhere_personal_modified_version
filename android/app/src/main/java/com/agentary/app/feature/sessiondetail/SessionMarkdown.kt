package com.agentary.app.feature.sessiondetail

import com.agentary.app.feature.cache.hotStringBytes
import com.agentary.app.feature.files.normalizeSpacedLinkDestinations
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

private val MarkdownListMarkerRegex = Regex("^(?:[-+*]|\\d{1,9}[.)])(?:\\s|$)")
private val MarkdownLinkDefinitionRegex = Regex("(?m)^ {0,3}\\[[^\\]\\n]+\\]:")

/**
 * Offset of the last top-level block boundary that can be parsed on its own.
 * The boundary is the start of a line following a blank line outside a fenced
 * code block, where the line cannot continue a preceding list, quote, HTML or
 * indented-code block. Everything before it is unaffected by whatever streams in.
 */
internal fun stableMarkdownBoundary(text: String): Int {
    var boundary = 0
    var fenceOpen = false
    var fenceChar = '`'
    var fenceLength = 0
    var lineStart = 0
    var previousLineBlank = false
    var sawContent = false
    while (lineStart < text.length) {
        val newline = text.indexOf('\n', lineStart)
        val lineEnd = if (newline >= 0) newline else text.length
        val line = text.substring(lineStart, lineEnd)
        val nextLineStart = if (newline >= 0) newline + 1 else text.length
        if (fenceOpen) {
            if (isMarkdownFenceClose(line, fenceChar, fenceLength)) fenceOpen = false
            previousLineBlank = false
        } else {
            val opening = markdownFenceOpening(line)
            when {
                opening != null -> {
                    if (previousLineBlank && sawContent) boundary = lineStart
                    fenceOpen = true
                    fenceChar = opening.first
                    fenceLength = opening.second
                    previousLineBlank = false
                    sawContent = true
                }
                line.isBlank() -> previousLineBlank = true
                else -> {
                    if (previousLineBlank && sawContent && isSafeMarkdownBlockStart(line)) {
                        boundary = lineStart
                    }
                    previousLineBlank = false
                    sawContent = true
                }
            }
        }
        lineStart = nextLineStart
        if (newline < 0) break
    }
    return boundary
}

private fun isSafeMarkdownBlockStart(line: String): Boolean {
    val first = line.firstOrNull() ?: return false
    if (first == ' ' || first == '\t') return false
    if (first == '>' || first == '<') return false
    return !MarkdownListMarkerRegex.containsMatchIn(line)
}

private fun markdownFenceOpening(line: String): Pair<Char, Int>? {
    var index = 0
    while (index < line.length && index < 3 && line[index] == ' ') index++
    if (index >= line.length) return null
    val char = line[index]
    if (char != '`' && char != '~') return null
    var end = index
    while (end < line.length && line[end] == char) end++
    val length = end - index
    if (length < 3) return null
    if (char == '`' && line.indexOf('`', end) >= 0) return null
    return char to length
}

private fun isMarkdownFenceClose(line: String, char: Char, minLength: Int): Boolean {
    var index = 0
    while (index < line.length && index < 3 && line[index] == ' ') index++
    var end = index
    while (end < line.length && line[end] == char) end++
    if (end - index < minLength) return false
    return line.substring(end).isBlank()
}

/**
 * Parses a growing streaming reply once per completed top-level block:
 * the parsed prefix is kept and only the tail block is re-parsed per token.
 * Link reference definitions and non-append changes fall back to a full parse.
 */
internal class StreamingMarkdownParseCache {
    private var text: String = ""
    private var boundary: Int = 0
    private var prefix: ParsedSessionMarkdown? = null
    private var lastResult: ParsedSessionMarkdown? = null

    fun parse(input: String): ParsedSessionMarkdown {
        if (input == text) {
            return lastResult ?: parseSessionMarkdown(input).also {
                text = input
                lastResult = it
            }
        }
        if (text.isNotEmpty() && input.startsWith(text) &&
            !MarkdownLinkDefinitionRegex.containsMatchIn(input)
        ) {
            text = input
            val candidate = stableMarkdownBoundary(input)
            if (candidate > boundary) {
                val chunkText = input.substring(boundary, candidate)
                if (chunkText.isNotBlank()) {
                    val chunk = parseSessionMarkdown(chunkText)
                    prefix = when (val existing = prefix) {
                        null -> chunk
                        else -> existing.combine(chunk)
                    }
                    boundary = candidate
                }
            }
            val tailText = input.substring(boundary)
            val result = when {
                tailText.isBlank() -> prefix ?: parseSessionMarkdown(input)
                prefix == null -> parseSessionMarkdown(tailText)
                else -> prefix!!.combine(parseSessionMarkdown(tailText))
            }
            lastResult = result
            return result
        }
        text = input
        boundary = 0
        prefix = null
        return parseSessionMarkdown(input).also { lastResult = it }
    }
}

/** Concatenates two independently parsed, block-boundary-aligned segments. */
internal fun ParsedSessionMarkdown.combine(next: ParsedSessionMarkdown): ParsedSessionMarkdown {
    if (next.blocks.isEmpty()) return this
    return ParsedSessionMarkdown(
        mathSource = MarkdownMathSource.combine(mathSource, next.mathSource),
        blocks = blocks + next.blocks,
    )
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

        /** Combines token maps and regexes from two parsed segments (tokens carry distinct nonces). */
        fun combine(first: MarkdownMathSource, second: MarkdownMathSource): MarkdownMathSource {
            if (!first.hasMath && !second.hasMath) {
                return MarkdownMathSource(first.markdown + second.markdown, emptyMap(), null)
            }
            val expressions = LinkedHashMap<String, MathExpression>(
                first.expressionsByToken.size + second.expressionsByToken.size,
            )
            expressions.putAll(first.expressionsByToken)
            expressions.putAll(second.expressionsByToken)
            val patterns = listOfNotNull(first.tokenRegex?.pattern, second.tokenRegex?.pattern)
            return MarkdownMathSource(
                markdown = first.markdown + second.markdown,
                expressionsByToken = expressions,
                tokenRegex = if (patterns.isEmpty()) null else Regex(patterns.joinToString("|")),
            )
        }
    }
}
