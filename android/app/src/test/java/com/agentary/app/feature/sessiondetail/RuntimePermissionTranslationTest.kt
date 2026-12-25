package com.agentary.app.feature.sessiondetail

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class RuntimePermissionTranslationTest {
    @Test
    fun claudeModesMapToTheirOwnTranslations() {
        assertEquals(
            RuntimePermissionTranslation.ClaudeDefault,
            runtimePermissionTranslation("claude", "default"),
        )
        assertEquals(
            RuntimePermissionTranslation.ClaudeAcceptEdits,
            runtimePermissionTranslation("claude", "acceptEdits"),
        )
        assertEquals(
            RuntimePermissionTranslation.ClaudePlan,
            runtimePermissionTranslation("claude", "plan"),
        )
        assertEquals(
            RuntimePermissionTranslation.ClaudeAuto,
            runtimePermissionTranslation("claude", "auto"),
        )
        assertEquals(
            RuntimePermissionTranslation.ClaudeBypassPermissions,
            runtimePermissionTranslation("claude", "bypassPermissions"),
        )
    }

    @Test
    fun claudeModesComeFromCatalogLabelKeyToo() {
        assertEquals(
            RuntimePermissionTranslation.ClaudeBypassPermissions,
            runtimePermissionTranslation(
                "claude",
                "sel_permission_aOJMIEr1oKW6ZNWqYy6WYMzG",
                mapOf("i18n" to mapOf("labelKey" to "dashboard.new.permissionModes.claude.bypassPermissions.label")),
            ),
        )
    }

    @Test
    fun codexIdsStillResolveWithoutClaudeBranch() {
        assertEquals(
            RuntimePermissionTranslation.RequestApproval,
            runtimePermissionTranslation("codex", "request_approval"),
        )
        // A Claude-only id must not turn into a Claude label for other runtimes.
        assertNull(runtimePermissionTranslation("dsh", "bypassPermissions"))
    }
}
