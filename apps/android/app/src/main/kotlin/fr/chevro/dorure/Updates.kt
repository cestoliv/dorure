package fr.chevro.dorure

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.content.pm.PackageInstaller.SessionParams
import android.os.Build
import android.util.Log
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import java.io.IOException
import java.io.InputStream
import java.net.URL
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONException
import org.json.JSONObject

private const val LATEST = "https://api.github.com/repos/cestoliv/dorure/releases/latest"
private const val TAG = "Updates"

/** A release that is newer than this app. */
data class Release(val version: String, val apk: String)

/** Offers the latest release of GitHub and installs it. Use it on the main thread. */
class Updates(private val context: Context) {
    private val scope: CoroutineScope = MainScope()
    private var installation: Job? = null

    /** What the dialog offers. */
    var release by mutableStateOf<Release?>(null)
        private set
    var isInstalling by mutableStateOf(false)
        private set
    var hasFailed by mutableStateOf(false)
        private set

    /** In this process. */
    var hasChecked = false
        private set

    /** The screen of Android that asks the person. */
    var confirmation by mutableStateOf<Intent?>(null)
        private set

    private val action = "${context.packageName}.INSTALL_STATUS"

    init {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) = onStatus(intent)
        }
        ContextCompat.registerReceiver(
            context,
            receiver,
            IntentFilter(action),
            ContextCompat.RECEIVER_NOT_EXPORTED
        )
    }

    fun check() {
        hasChecked = true
        // Android refuses an update that has another key.
        if (!BuildConfig.IS_RELEASED || isInstalling) return
        scope.launch {
            try {
                val json = withContext(Dispatchers.IO) {
                    open(LATEST) { _, body -> body.bufferedReader().readText() }
                }
                release = newerRelease(json, BuildConfig.VERSION_NAME)
                hasFailed = false
            } catch (error: IOException) {
                // The next start checks again.
                Log.i(TAG, "no answer from GitHub", error)
            } catch (error: JSONException) {
                Log.w(TAG, "GitHub gave another answer", error)
            }
        }
    }

    fun dismiss() {
        installation?.cancel()
        isInstalling = false
        confirmation = null
        release = null
    }

    /** Only while the app is on screen, because Android ignores it otherwise. */
    fun confirm() {
        val intent = confirmation ?: return
        confirmation = null
        // The person can leave that screen without an answer, and then start over.
        isInstalling = false
        context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    fun install() {
        val apk = release?.apk ?: return
        isInstalling = true
        hasFailed = false
        installation = scope.launch {
            try {
                withContext(Dispatchers.IO) { download(apk) }
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                // The policy of a device can forbid it.
                fail(error.toString())
            }
        }
    }

    /** Android checks the APK, its key and its version, and then asks the person. */
    private fun CoroutineScope.download(apk: String) {
        val installer = context.packageManager.packageInstaller
        val params = SessionParams(SessionParams.MODE_FULL_INSTALL)
        params.setAppPackageName(context.packageName)
        val id = installer.createSession(params)
        try {
            installer.openSession(id).use { session ->
                open(apk) { size, body ->
                    session.openWrite("dorure.apk", 0, size).use {
                        body.copyTo(it)
                        session.fsync(it)
                    }
                }
                // The person can dismiss the dialog during the download.
                ensureActive()
                val intent = Intent(action).setPackage(context.packageName)
                // Android adds the status to it.
                val mutable =
                    if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
                val flags = PendingIntent.FLAG_UPDATE_CURRENT or mutable
                session.commit(PendingIntent.getBroadcast(context, id, intent, flags).intentSender)
            }
        } catch (error: Exception) {
            installer.abandonSession(id)
            throw error
        }
    }

    private fun onStatus(intent: Intent) {
        when (
            val status = intent.getIntExtra(
                PackageInstaller.EXTRA_STATUS,
                PackageInstaller.STATUS_FAILURE
            )
        ) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> if (isInstalling) {
                confirmation =
                    IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java)
            }

            // The person said no to Android.
            PackageInstaller.STATUS_FAILURE_ABORTED -> isInstalling = false

            // Android ends the app before it can see a success.
            PackageInstaller.STATUS_SUCCESS -> Unit

            else -> {
                val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                fail("status $status: $message")
            }
        }
    }

    private fun fail(reason: String) {
        Log.w(TAG, "the update failed: $reason")
        isInstalling = false
        hasFailed = true
    }
}

private fun <T> open(url: String, read: (size: Long, body: InputStream) -> T): T {
    val connection = URL(url).openConnection() as? HttpsURLConnection
        ?: throw IOException("$url has no TLS")
    try {
        connection.connectTimeout = 15_000
        connection.readTimeout = 15_000
        // By default, it names the device.
        connection.setRequestProperty("User-Agent", "dorure")
        return connection.inputStream.use { read(connection.contentLengthLong, it) }
    } finally {
        connection.disconnect()
    }
}

/** The release in an answer of GitHub, if it is newer than [current] and has an APK. */
internal fun newerRelease(json: String, current: String): Release? {
    val answer = JSONObject(json)
    val version = answer.getString("tag_name").removePrefix("v")
    val newer = numbers(version) ?: return null
    if (newer <= (numbers(current) ?: return null)) return null
    val assets = answer.getJSONArray("assets")
    return (0 until assets.length())
        .map { assets.getJSONObject(it).getString("browser_download_url") }
        .find { it.endsWith(".apk") }
        ?.let { Release(version, it) }
}

private fun numbers(version: String): KotlinVersion? {
    val parts = version.split(".").map { it.toIntOrNull() ?: return null }
    if (parts.size != 3 || parts.any { it !in 0..KotlinVersion.MAX_COMPONENT_VALUE }) return null
    return KotlinVersion(parts[0], parts[1], parts[2])
}

@Composable
fun UpdateDialog(updates: Updates) {
    val release = updates.release ?: return
    LifecycleResumeEffect(updates.confirmation) {
        updates.confirm()
        onPauseOrDispose {}
    }
    UpdateDialog(
        release.version,
        updates.isInstalling,
        updates.hasFailed,
        updates::dismiss,
        updates::install
    )
}

@Composable
internal fun UpdateDialog(
    version: String,
    isInstalling: Boolean,
    hasFailed: Boolean,
    onDismiss: () -> Unit,
    onInstall: () -> Unit
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        // A dialog is a window of its own, so the flag of the app does not reach it.
        modifier = Modifier.semantics { testTagsAsResourceId = true },
        title = { Text("Dorure $version is available") },
        text = {
            Text(
                when {
                    isInstalling -> "Downloading. Android then asks you to confirm."
                    hasFailed -> "The update failed. Check your connection, then try again."
                    else -> "This device has ${BuildConfig.VERSION_NAME}. Your tasks stay."
                }
            )
        },
        confirmButton = {
            TextButton(onInstall, Modifier.testTag("update-install"), enabled = !isInstalling) {
                Text(if (hasFailed) "Try again" else "Update")
            }
        },
        dismissButton = {
            TextButton(onDismiss, Modifier.testTag("update-later")) { Text("Later") }
        }
    )
}
