package org.openheadstage.app

import android.content.Intent
import java.io.File
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RulesTest {
    private val action = "org.openheadstage.app.MEASURE"
    private val alias = "org.openheadstage.app.MeasureStart"

    @Test
    fun aCallAloneResumes() {
        val focus = FocusResume()
        focus.lostForAWhile(playing = true)
        assertTrue(focus.pending)
    }

    @Test
    fun headphonesPulledDuringACallDoNotResume() {
        val focus = FocusResume()
        focus.lostForAWhile(playing = true)
        assertTrue(focus.unplugged(playing = false))
        assertFalse(focus.pending)
    }

    @Test
    fun aPausedSoundStaysPausedAfterACall() {
        val focus = FocusResume()
        focus.lostForAWhile(playing = false)
        assertFalse(focus.pending)
    }

    @Test
    fun onlyTheProtectedAliasStartsMeasuring() {
        assertTrue(adbCommand("MEASURE", action, alias, Intent.FLAG_ACTIVITY_NEW_TASK))
        assertFalse(adbCommand("MEASURE", action, "org.openheadstage.app.MainActivity", 0))
        assertFalse(adbCommand("MEASURE", action, alias, Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY))
        assertFalse(adbCommand("MEASURE", Intent.ACTION_MAIN, alias, 0))
    }

    @Test
    fun theAliasNeedsAPermissionAppsCannotHave() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        val block = manifest.substringAfter("<activity-alias").substringBefore("/>")
        assertTrue(block.contains("android:name=\".MeasureStart\""))
        assertTrue(block.contains("android:permission=\"android.permission.DUMP\""))
    }
}
