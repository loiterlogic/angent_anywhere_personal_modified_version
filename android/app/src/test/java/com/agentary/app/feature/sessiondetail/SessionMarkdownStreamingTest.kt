package com.agentary.app.feature.sessiondetail

import org.commonmark.node.Code
import org.commonmark.node.FencedCodeBlock
import org.commonmark.node.IndentedCodeBlock
import org.commonmark.node.Link
import org.commonmark.node.Node
import org.commonmark.node.Text
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionMarkdownStreamingTest {
    private fun dump(parsed: ParsedSessionMarkdown): String {
        val builder = StringBuilder()
        fun visit(node: Node) {
            when (node) {
                is Text -> builder.append(parsed.mathSource.restoreLiteral(node.literal))
                is Code -> builder.append('`').append(parsed.mathSource.restoreLiteral(node.literal)).append('`')
                is FencedCodeBlock -> builder.append("<fence>").append(node.literal).append("</fence>")
                is IndentedCodeBlock -> builder.append("<indent>").append(node.literal).append("</indent>")
                is Link -> builder.append("[link:").append(node.destination).append(']')
            }
            var child = node.firstChild
            while (child != null) {
                visit(child)
                child = child.next
            }
        }
        parsed.blocks.forEach {
            visit(it)
            builder.append('\n')
        }
        return builder.toString()
    }

    @Test
    fun boundarySkipsFencedCodeAndListContinuations() {
        val text = "intro\n\n```\ncode\n\nmore\n```\n\n- item\n\n- item2\n\nafter\n"
        val boundary = stableMarkdownBoundary(text)
        assertEquals(text.indexOf("after"), boundary)

        val fenceOnly = "intro\n\n```\ncode\n\nstill code\n"
        // A boundary may sit at the fence start, never at the blank line inside it.
        assertEquals(fenceOnly.indexOf("```"), stableMarkdownBoundary(fenceOnly))
        assertEquals(0, stableMarkdownBoundary("para\n\n    indented\n"))
        assertEquals(0, stableMarkdownBoundary("para\n\n> quote\n"))
    }

    @Test
    fun growingStreamMatchesFullParse() {
        val full = buildString {
            append("# Title\n\n")
            append("First paragraph with **bold** text and \$x + y\$.\n\n")
            append("- one\n- two\n\n")
            append("```kotlin\nval a = 1\n\nval b = 2\n```\n\n")
            append("| a | b |\n| --- | --- |\n| 1 | 2 |\n\n")
            append("Closing paragraph with more words.\n")
        }
        val expected = dump(parseSessionMarkdown(full))
        val cache = StreamingMarkdownParseCache()
        val parsed = StringBuilder()
        var index = 0
        while (index < full.length) {
            val step = if (index % 7 == 0) 1 else 11
            index = minOf(full.length, index + step)
            parsed.setLength(0)
            parsed.append(full, 0, index)
            cache.parse(parsed.toString())
        }
        assertEquals(expected, dump(cache.parse(full)))
    }

    @Test
    fun parsedPrefixBlocksAreReusedAcrossUpdates() {
        val cache = StreamingMarkdownParseCache()
        cache.parse("para1\n\npara2")
        val second = cache.parse("para1\n\npara2 more")
        val third = cache.parse("para1\n\npara2 more text")
        assertSame(second.blocks.first(), third.blocks.first())
        assertEquals(dump(parseSessionMarkdown("para1\n\npara2 more text")), dump(third))
    }

    @Test
    fun mathTokensSurviveSegmentCombination() {
        val cache = StreamingMarkdownParseCache()
        val text = "before \$a^2\$\n\nmiddle \$\$b_1\$\$\n\nafter \$c\$\n"
        var parsed = cache.parse(text)
        parsed = cache.parse(text)
        val restored = dump(parsed)
        assertTrue(restored.contains("\$a^2\$"))
        assertTrue(restored.contains("\$\$b_1\$\$"))
        assertTrue(restored.contains("\$c\$"))
        assertEquals(dump(parseSessionMarkdown(text)), restored)
    }

    @Test
    fun linkReferenceDefinitionsFallBackToFullParse() {
        val full = "[ref]: https://example.com\n\nSee [ref] and [ref][r2].\n\n[r2]: https://second.example\n"
        val cache = StreamingMarkdownParseCache()
        for (end in 1..full.length) {
            cache.parse(full.substring(0, end))
        }
        val parsed = cache.parse(full)
        val rendered = dump(parsed)
        assertTrue(rendered.contains("[link:https://example.com]"))
        assertTrue(rendered.contains("[link:https://second.example]"))
    }
}
