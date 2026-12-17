package com.agentsanywhere.app.macrobenchmark

import androidx.benchmark.macro.junit4.BaselineProfileRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.LargeTest
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Generates `app/src/main/baseline-prof.txt` from a real device/emulator run.
 *
 * This test is compiled here but not executed in the headless workspace (no
 * device). Run it on an API 26+ device with:
 *   ./gradlew :macrobenchmark:pixel6Api34GenerateBaselineProfile
 * and copy the produced `baseline-prof.txt` into `app/src/main/`.
 */
@LargeTest
@RunWith(AndroidJUnit4::class)
class BaselineProfileGenerator {
    @get:Rule
    val rule = BaselineProfileRule()

    @Test
    fun generate() = rule.collect(
        packageName = TARGET_PACKAGE,
        includeInStartupProfile = true,
    ) {
        pressHome()
        startActivityAndWait()
    }

    private companion object {
        const val TARGET_PACKAGE = "com.agentsanywhere.app"
    }
}
