package com.agentsanywhere.app.api

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DeviceAppsApiTest {
    @Test
    fun parsesAppsList() {
        val apps = DeviceAppsApi().parseApps(
            JSONObject(
                """{"connectorId":"conn_x","apps":[
                    {"appId":"antigravity","name":"Antigravity","icon":"antigravity","running":false},
                    {"appId":"chatgpt","name":"ChatGPT","icon":null,"running":true}
                ],"serverTime":"2026-12-04T08:00:00Z"}""",
            ),
        )

        assertEquals(2, apps.size)
        assertEquals("antigravity", apps[0].appId)
        assertEquals("Antigravity", apps[0].name)
        assertEquals("antigravity", apps[0].icon)
        assertFalse(apps[0].running)
        assertNull(apps[1].icon)
        assertTrue(apps[1].running)
    }

    @Test
    fun missingFieldsUseDefaultsAndInvalidEntriesAreSkipped() {
        val apps = DeviceAppsApi().parseApps(
            JSONObject(
                """{"apps":[{"appId":"x"},{"name":"no id"},null]}""",
            ),
        )

        assertEquals(1, apps.size)
        assertEquals("x", apps[0].name)
        assertNull(apps[0].icon)
        assertFalse(apps[0].running)
    }

    @Test
    fun emptyOrMissingAppsYieldsEmptyList() {
        assertTrue(DeviceAppsApi().parseApps(JSONObject("{}")).isEmpty())
        assertTrue(DeviceAppsApi().parseApps(JSONObject("""{"apps":[]}""")).isEmpty())
    }

    @Test
    fun parsesLaunchResponse() {
        val launch = DeviceAppsApi().parseLaunch(
            JSONObject(
                """{"connectorId":"conn_x","appId":"antigravity","launched":true,
                   "alreadyRunning":true,"serverTime":"2026-12-04T08:00:00Z"}""",
            ),
            fallbackAppId = "fallback",
        )

        assertEquals("antigravity", launch.appId)
        assertTrue(launch.launched)
        assertTrue(launch.alreadyRunning)
    }

    @Test
    fun launchResponseMissingFieldsFallBack() {
        val launch = DeviceAppsApi().parseLaunch(JSONObject("{}"), fallbackAppId = "requested")

        assertEquals("requested", launch.appId)
        assertFalse(launch.launched)
        assertFalse(launch.alreadyRunning)
    }
}