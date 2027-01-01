package org.openheadstage.app

import android.content.Context
import android.net.Uri
import android.widget.LinearLayout

/** Optional platform extension hook (no-op in standard public builds). */
object PlatformExt {
    val available: Boolean = false
    val menuTitle: String = ""
    val sheetHeading: String = ""
    val diagnosticsName: String = "Platform extension"
    fun iconRes(): Int = R.drawable.ic_chip
    fun init(context: Context) {}
    fun notifyDspParametersChanged() {}
    fun isExtFeed(feed: Feed?): Boolean = false
    fun isReady(): Boolean = false
    fun createFeed(onNote: () -> Unit): Feed = TuneFeed()
    fun track(playing: Boolean): Track = Track("", "")
    fun refreshAsync() {}
    fun buildSheet(sheets: Sheets, body: LinearLayout): () -> Unit = {}
    fun exportPackageTitle(): String = ""
    fun writeExportPackage(activity: MainActivity, uri: Uri, onDone: (String) -> Unit) {}
}
