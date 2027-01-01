package org.openheadstage.app

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CaptureRulesTest {
    // Lines as Android 16 prints them.
    private fun line(piid: Int, uid: Int, session: Int, state: String = "started", flags: String = "0xA00(FLAG_DEEP_BUFFER+FLAG_MUTE_HAPTIC)", usage: String = "USAGE_MEDIA") =
        "  AudioPlaybackConfiguration piid:$piid deviceIds:[2] type:android.media.AudioTrack u/pid:$uid/17997 state:$state " +
            "attr:AudioAttributes: usage=$usage content=CONTENT_TYPE_MUSIC flags=$flags  tags= bundle=null sessionId:$session " +
            "mutedState:none  FormatInfo{isSpatialized=false, channelMask=0x3, sampleRate=48000}"

    private val dump = """
        |PlaybackActivityMonitor dump time: 1:33:24 PM
        |
        |playback listeners:
        | 772(S) 1035(S)
        |
        |  players:
        |(not logged)${line(103, 1000, 0, "idle", "0x800(FLAG_MUTE_HAPTIC)", "USAGE_ASSISTANCE_SONIFICATION")}
        |${line(1295, 10222, 1297)}
        |${line(1296, 10223, 1305, "paused", "0x1A00(FLAG_DEEP_BUFFER+FLAG_MUTE_HAPTIC+FLAG_NO_SYSTEM_CAPTURE)")}
        |
        |  ducked players piids:
        |
        |Events log: playback activity
        |12-27 13:00:00:000 new player piid:9 ${line(9, 10230, 99)}
    """.trimMargin()

    private val ours = 10224
    private fun play(uid: Int, session: Int, started: Boolean = true, flags: Int = 0xA00, usage: String = "USAGE_MEDIA") =
        Playback(uid, session, usage, flags, started)

    @Test
    fun readsTheListOfPlayersButNotTheHistory() {
        assertEquals(
            listOf(
                Playback(1000, 0, "USAGE_ASSISTANCE_SONIFICATION", 0x800, false),
                Playback(10222, 1297, "USAGE_MEDIA", 0xA00, true),
                Playback(10223, 1305, "USAGE_MEDIA", 0x1A00, false),
            ),
            readPlayers(dump),
        )
    }

    @Test
    fun aRefusedDumpIsNotAnEmptyList() {
        assertNull(readPlayers("Permission Denial: can't dump audio"))
        assertEquals(emptyList<Playback>(), readPlayers("  players:\n\n  ducked players piids:\n"))
    }

    @Test
    fun neverOurOwnSoundNorAnotherUsers() {
        val apps = byApp(listOf(play(ours, 7), play(1_010_222, 8), play(10222, 9)), ours)
        assertEquals(mapOf(10222 to Sessions(started = setOf(9))), apps)
    }

    @Test
    fun onlySoundThatAndroidLetsAppsCapture() {
        val kinds = listOf("USAGE_ALARM", "USAGE_VOICE_COMMUNICATION", "USAGE_NOTIFICATION_RINGTONE", "USAGE_ASSISTANCE_SONIFICATION")
        assertTrue(byApp(kinds.map { play(10222, 9, usage = it) }, ours).isEmpty())
        for (kind in listOf("USAGE_MEDIA", "USAGE_GAME", "USAGE_UNKNOWN")) {
            assertEquals(setOf(9), byApp(listOf(play(10222, 9, usage = kind)), ours)[10222]?.started)
        }
    }

    @Test
    fun pausedPlayersAreKnownBeforeTheyStart() {
        val apps = byApp(listOf(play(10222, 9), play(10222, 10, started = false), play(10222, 9, started = false)), ours)
        assertEquals(Sessions(started = setOf(9), idle = setOf(10)), apps[10222])
    }

    @Test
    fun aPlayerThatRefusesIsNeverSilenced() {
        for (flag in listOf(0x400, 0x1000)) {
            assertEquals(Sessions(refused = true), byApp(listOf(play(10222, 9, flags = flag)), ours)[10222])
            // Nor a paused one, nor another player's paused half of the same session.
            assertEquals(Sessions(), byApp(listOf(play(10222, 9, false, flag)), ours)[10222])
            assertEquals(Sessions(refused = true), byApp(listOf(play(10222, 9, true, flag), play(10222, 9, false)), ours)[10222])
        }
    }

    @Test
    fun aPlayerThatSharesItsSessionWithARefusedOneIsHeardDirectly() {
        for (refusedPlays in listOf(true, false)) {
            val players = listOf(play(10222, 9), play(10222, 9, refusedPlays, 0x400), play(10222, 10, started = false))
            val sessions = byApp(players, ours)[10222]!!
            assertEquals(Sessions(started = setOf(0), idle = setOf(10), refused = refusedPlays), sessions)
            // Not silenced, so not played by us either.
            val rule = AppRule(0)
            assertEquals(Stage.LOUD, rule.step(100, sessions, 90))
            assertFalse(rule.silences(100))
        }
    }

    private val flinger = """
        |Output thread 0x77c6ac2dc790, name AudioOut_D, tid 723, type 0 (MIXER):
        |  3 Tracks of which 2 are active
        |    Type     Id Active Client(pid/uid) Session Port Id S  Flags   Format Chn mask  SRate ST Usg CT  G db  L dB  R dB  VS dB  PortVol dB  PortMuted   Server FrmCnt  FrmRdy F Underruns  Flushed BitPerfect InternalMute   Latency
        |            129    yes   13514/  10224     561     152 A  0x000 00000005 00000003  48000  3   1  2   -33     0     0     0          -33      false 001F3600   1920r   1920 A         0        0      false        false  127.09 t
        |       S     57     no     772/   1000     129      17 S  0x600 00000001 00000003  48000  1   d  4   -17    -6    -6     0          -11      false 00017220   4512       0 f         0        0      false        false   87.37 k
        |            124    yes   13508/  10222     537     140 A  0x000 00000005 00000003  48000  3   1  2   -39    -6    -6  -6.0          -33      false 0023DC00   9600    9600 A         0        0      false        false  287.09 t
        |            125    yes   13508/  10222     538     141 A  0x000 00000005 00000003  48000  3   1  2  -inf  -inf  -inf     0          -33      false 0023DC00   9600    9600 A         0        0      false        false  287.09 t
        |            126     no   13508/  10222     537     142 A  0x000 00000005 00000003  48000  3   1  2  -inf  -inf  -inf     0          -33      false 0023DC00   9600    9600 A         0        0      false        false  287.09 t
        |            127    yes   13508/  10222     539     143 A  0x000 00000005 00000003  48000  3   1  2   -33     0     0     0          -33      false 0023DC00   9600    9600 A         0        0      false        false  287.09 t
        |            128    yes   13508/  10222     539     144 A  0x000 00000005 00000003  48000  3   1  2  -inf  -inf  -inf     0          -33      false 0023DC00   9600    9600 A         0        0      false        false  287.09 t
        |  0 Effect Chains
        |  Local log:
        |                                                         Type     Id Active Client(pid/uid) Session Port Id S  Flags   Format Chn mask  SRate ST Usg CT  G db  L dB  R dB  VS dB  PortVol dB  PortMuted   Server FrmCnt  FrmRdy F Underruns  Flushed BitPerfect
        |   12-27 13:05:21.029 AT::add       (0x77c504e10428)          83     no    8990/  10222     273      71 A  0x000 00000005 00000003  48000  3   1  2  -inf   -20   -20     0          -33      false 00000000   9600       0 f         0        0      false
        |Historical Thread Log 12-27 13:14:40.967 -
        |-    Type     Id Active Client(pid/uid) Session Port Id S  Flags   Format Chn mask  SRate ST Usg CT  G db  L dB  R dB  VS dB  PortVol dB  PortMuted
        |-           124    yes   13508/  10222     537     140 A  0x000 00000005 00000003  48000  3   1  2   -73   -40   -40     0          -33      false 0023DC00   9600
    """.trimMargin()

    @Test
    fun readsTheVolumeOfEachTrackThatPlaysNow() {
        val volumes = readVolumes(flinger)
        assertEquals(setOf(561, 129, 537, 538, 539), volumes.keys)
        assertEquals(listOf(1f), volumes[561])
        assertEquals("one that stands still does not count", 0.251f, volumes[537]!!.single(), 0.001f) // -6 and -6 dB
        assertEquals("but it does when none plays", 0.501f, volumes[129]!!.single(), 0.001f)
        assertTrue(volumes[538]!!.single() < 1e-6f)
        assertEquals(listOf(true, false), volumes[539]!!.map { it > 0.5f })
        assertTrue(readVolumes("nothing of the kind").isEmpty())
    }

    @Test
    fun readsTrackVolumesWhenVendorHeaderWrapsOntoSecondLine() {
        val wrapped = """
            |Output thread 0xb400007484cedfc0, name AudioOut_D, tid 723, type 0 (MIXER):
            |    Type     Id Active Client(pid/uid) Session Port Id S  Flags   Format Chn mask  SRate ST Usg CT  G db  L dB  R dB  VS dB  PortVol dB  PortMuted   Server FrmCnt  FrmRdy F Underruns  Flushed BitPerfect InternalMute   Latency
            | Spat Meta Sce Silent Top
            |            983    yes    4864/  10238   14337    1225 S  0x404 00000001 00000001  48000  0   2  4   -20    -6    -6     0            0      false 00002C83  24000       0 f         0        0      false        false   65.08 k    0    1  10      0    0
            |       S   1057     no    4864/  10238   15177    1307 S  0x600 00000001 00000001  44100  1   d  4  -inf  -inf  -inf     0         -9.4       true 000015F4   5620       0 f         0        0      false        false   59.34 k    0    1   0      0    0
            |  0 Effect Chains
        """.trimMargin()
        val volumes = readVolumes(wrapped)
        assertEquals(setOf(14337, 15177), volumes.keys)
        assertEquals(0.501f, volumes[14337]!!.single(), 0.001f)
        assertTrue(volumes[15177]!!.single() < 1e-6f)
    }

    @Test
    fun theQuietestPlayerSetsTheVolume() {
        val volumes = mapOf(1 to listOf(1f), 2 to listOf(0.5f, 0.7f), 3 to listOf(0f))
        assertEquals(1f, level(setOf(1), volumes), 0f)
        assertEquals(0.5f, level(setOf(1, 2), volumes), 0f)
        assertEquals(0f, level(setOf(3), volumes), 0f)
        assertEquals("not listed", 1f, level(setOf(9), volumes), 0f)
        assertEquals(1f, level(emptySet(), volumes), 0f)
    }

    @Test
    fun aMutedPlayerBesideAnAudibleOneIsNoticed() {
        val volumes = mapOf(1 to listOf(1f), 2 to listOf(0f), 3 to listOf(0f, 0.5f), 4 to listOf(0.01f))
        assertTrue(partlyMuted(setOf(1, 2), volumes))
        assertTrue("two players in one session", partlyMuted(setOf(3), volumes))
        assertTrue("one that is not listed yet is taken for audible", partlyMuted(setOf(2, 9), volumes))
        assertFalse("quiet is not muted", partlyMuted(setOf(1, 4), volumes))
        assertFalse(partlyMuted(setOf(1), volumes))
        assertFalse("all muted: the captured sound is muted too", partlyMuted(setOf(2), volumes))
        assertFalse(partlyMuted(emptySet(), volumes))
    }

    @Test
    fun anAppWithAMutedPlayerIsHeardDirectly() {
        val rule = AppRule(0)
        assertEquals(Stage.SOUND, rule.step(100, one, 90))
        assertTrue(rule.silences(100))
        // The captured sound fades out before the original comes back.
        assertEquals(Stage.MUTED, rule.step(150, one, 140, partlyMuted = true))
        assertTrue(rule.silences(150))
        rule.step(150 + FADE_MS, one, 290, partlyMuted = true)
        assertFalse(rule.silences(150 + FADE_MS))
        // However long it lasts, it is no refusal.
        assertEquals(Stage.MUTED, rule.step(60_000, one, 59_990, partlyMuted = true))
        assertEquals("only sound from now on counts", Stage.LISTEN, rule.step(60_050, one, 59_990))
        assertEquals(Stage.SOUND, rule.step(60_100, one, 60_090))
        // One that cannot be silenced anyway is not silenced for a fade either.
        rule.cannotSilence(one)
        assertEquals(Stage.LOUD, rule.step(60_150, one, 60_140, partlyMuted = true))
        assertFalse(rule.silences(60_150))
    }

    private val one = Sessions(started = setOf(9))

    @Test
    fun theOriginalIsHeardUntilSoundArrives() {
        val rule = AppRule(0)
        assertEquals(Stage.LISTEN, rule.step(100, one, 0))
        assertEquals(Stage.LISTEN, rule.step(2_900, one, 0))
        assertEquals(Stage.SOUND, rule.step(2_950, one, 2_940))
    }

    @Test
    fun anAppThatSendsOnlySilenceIsReportedAndHeardDirectly() {
        val rule = AppRule(0)
        rule.step(0, one, 0)
        assertEquals(Stage.REFUSES, rule.step(AppRule.SILENCE_MS, one, 0))
        assertEquals("sound after all", Stage.SOUND, rule.step(4_000, one, 3_990))
    }

    @Test
    fun soundThatStopsArrivingGivesTheOriginalBack() {
        val rule = AppRule(0)
        rule.step(100, one, 90)
        assertEquals("a short rest in the music", Stage.SOUND, rule.step(4_000, one, 90))
        assertEquals(Stage.REFUSES, rule.step(90 + AppRule.GAP_MS, one, 90))
    }

    @Test
    fun aPauseIsNoRefusal() {
        val rule = AppRule(0)
        rule.step(100, one, 90)
        assertEquals(Stage.SOUND, rule.step(20_000, Sessions(idle = setOf(9)), 90))
        assertEquals("still silenced when it goes on", Stage.SOUND, rule.step(20_100, one, 90))
        assertEquals(Stage.REFUSES, rule.step(25_000, one, 90))
    }

    @Test
    fun aPlayerThatRefusesIsReportedAtOnce() {
        assertEquals(Stage.REFUSES, AppRule(0).step(10, Sessions(refused = true), 0))
        val rule = AppRule(0)
        rule.step(100, one, 90)
        assertEquals(Stage.REFUSES, rule.step(200, Sessions(idle = setOf(9), refused = true), 90))
    }

    @Test
    fun aSessionThatCannotBeSilencedIsNeverHeardTwice() {
        val rule = AppRule(0)
        rule.step(100, one, 90)
        rule.cannotSilence(one)
        assertEquals(Stage.LOUD, rule.stage)
        assertEquals(Stage.LOUD, rule.step(200, one, 190))
        // Another session is another chance.
        assertEquals(Stage.SOUND, rule.step(300, Sessions(started = setOf(10)), 290))
        // The shared session stands for the sound of all apps.
        assertEquals(Stage.LOUD, rule.step(400, Sessions(started = setOf(0, 10)), 390))
        assertEquals(Stage.LOUD, AppRule(0).step(400, Sessions(started = setOf(-1)), 390))
    }

    @Test
    fun anAppIsLetGoOnlyWhenNothingPlayed() {
        val rule = AppRule(0)
        rule.step(50_000, one, 0)
        assertFalse(rule.gone(50_000 + AppRule.GONE_MS - 1))
        assertTrue(rule.gone(50_000 + AppRule.GONE_MS))
    }

    @Test
    fun silencesOnlyAppsWhoseCapturedSoundIsHeard() {
        val sessions = Sessions(started = setOf(9), idle = setOf(10, 0))
        assertEquals(setOf(9, 10, 11), silenced(listOf(sessions, Sessions(started = setOf(11)))))
        val rule = AppRule(0)
        assertFalse(rule.silences(0))
        assertEquals(Stage.SOUND, rule.step(100, one, 90))
        assertTrue(rule.silences(100))
        assertEquals(Stage.REFUSES, rule.step(6_000, one, 90))
        assertFalse(rule.silences(6_000))
    }

    @Test
    fun namesTheAppAndWhatIsHeard() {
        assertEquals("Listening. Start the sound in the other app.", describe(emptyList()))
        assertEquals("Through the room: Radio", describe(listOf(Triple("Radio", Stage.SOUND, one))))
        val two = describe(listOf(Triple("Radio", Stage.REFUSES, one), Triple("Tuner", Stage.LOUD, one)), listOf("Game"))
        assertTrue(two, "Radio: no sound arrives" in two)
        assertTrue(two, "Tuner: Android does not let Open Headstage silence" in two)
        assertTrue(two, "Game: too many apps" in two)
        val muted = describe(listOf(Triple("Radio", Stage.MUTED, one)))
        assertTrue(muted, "Radio: one of its players is muted" in muted)
        val eqOnly = describe(listOf(Triple("PlayerApp", Stage.EQ_ONLY, one)))
        assertTrue(eqOnly, "PlayerApp: headphone EQ active; app opts out of Android room capture." in eqOnly)
        val part = describe(listOf(Triple("Radio", Stage.SOUND, one.copy(refused = true))))
        assertTrue(part, "Part of the sound of Radio" in part)
    }

    @Test
    fun fitsThirtyBandSessionEqPlanWithoutBoostingAboveZeroDb() {
        assertNull(sessionEqPlan(FloatArray(0)))
        assertNull(sessionEqPlan(FloatArray(96) { 0.02f }))

        // +4 dB bass below 120 Hz, -2 dB treble above 4 kHz.
        val curve = FloatArray(96) { i ->
            val hz = curveHz(i, 96)
            when {
                hz < 120f -> 4f
                hz > 4000f -> -2f
                else -> 0f
            }
        }
        val plan = sessionEqPlan(curve)!!
        assertEquals(30, plan.bands.size)
        assertEquals(-4f, plan.preampDb, 0.05f)
        for (i in plan.bands.indices) {
            val b = plan.bands[i]
            assertTrue("net gain <= 0 dB at ${b.centerHz} Hz", plan.preampDb + b.gainDb <= 0.001f)
            if (i > 0) assertTrue("strictly increasing cutoff", b.cutoffHz > plan.bands[i - 1].cutoffHz)
        }
        assertEquals(20_000f, plan.bands.last().cutoffHz, 0.1f)
        assertEquals(4f, plan.bands.first().gainDb, 0.05f)
        assertEquals(-2f, plan.bands.last().gainDb, 0.05f)

        // Cuts only: preamp stays at 0 dB (never amplifies).
        val cutPlan = sessionEqPlan(FloatArray(96) { -3f })!!
        assertEquals(0f, cutPlan.preampDb, 0.001f)
        assertEquals(-3f, cutPlan.bands[15].gainDb, 0.05f)
    }

    @Test
    fun tracksActiveSessionIdsOfFlagRefusedPlayers() {
        val list = listOf(
            play(10222, 41, started = true, flags = 0x1000),
            play(10222, 42, started = false, flags = 0x1000),
            play(10223, 0, started = true, flags = 0x400),
            play(ours, 43, started = true, flags = 0x1000),
        )
        assertEquals(mapOf(10222 to setOf(41)), refusedSessions(list, ours))
    }

    @Test
    fun aCallStopsTheSoundAndItsEndResumesIt() {
        assertEquals(CallAction.HOLD, onMode(normal = false, playing = true, pending = false))
        assertEquals(CallAction.RESUME, onMode(normal = true, playing = false, pending = true))
        assertEquals("paused by the user", CallAction.NOTHING, onMode(normal = true, playing = false, pending = false))
        assertEquals(CallAction.NOTHING, onMode(normal = false, playing = false, pending = true))
        assertEquals(CallAction.NOTHING, onMode(normal = true, playing = true, pending = false))
    }

    @Test
    fun asksForWhatIsMissingInOrder() {
        assertEquals(Missing.ANDROID, missing(30, dump = true, record = true))
        assertEquals(Missing.DUMP, missing(31, dump = false, record = false))
        assertEquals(Missing.RECORD, missing(36, dump = true, record = false))
        assertEquals(Missing.NOTHING, missing(36, dump = true, record = true))
    }

    @Test
    fun theManifestKeepsTheCapturePrivate() {
        val manifest = File("src/main/AndroidManifest.xml").readText()
        for (name in listOf(".PlaybackService", ".Updated")) {
            assertTrue(name, Regex("""android:name="${Regex.escape(name)}"\s+android:exported="false"""").containsMatchIn(manifest))
        }
        assertTrue("mediaPlayback|mediaProjection" in manifest)
    }

    @Test
    fun aNumberIsHandedOverAsTwoHalvesLowFirst() {
        for (value in listOf(0, 1, -1, -20_000, 70_000, Int.MIN_VALUE)) {
            val (low, high) = halves(value)
            assertEquals(value, (high.toInt() shl 16) or (low.toInt() and 0xFFFF))
        }
    }

    @Test
    fun aMissingListOfPlayersIsAskedForAgain() {
        val line = "  AudioPlaybackConfiguration piid:7 deviceIds:[2] type:android.media.AudioTrack u/pid:10222/900 " +
            "state:started attr:AudioAttributes: usage=USAGE_MEDIA content=CONTENT_TYPE_MUSIC flags=0x0 tags= bundle=null sessionId:81"
        val good = "players:\n$line\n"
        val list = PlayerList()
        val players = list.read(good, 0)
        assertEquals(1, players?.size)
        assertEquals(players, list.read("cut short", 1_000))
        assertTrue(list.missing)
        assertEquals(players, list.read(good, 1_250))
        assertFalse(list.missing)
        // Another gap counts from its own start.
        assertEquals(players, list.read("", 5_000))
        assertEquals(players, list.read("", 7_999))
        assertNull(list.read("", 8_000))
        assertNull(PlayerList().read("Permission Denial: can't dump AudioService", 0))
    }
}
