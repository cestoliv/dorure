package fr.chevro.dorure

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.util.Log
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import fr.chevro.dorure.core.Change
import fr.chevro.dorure.core.Client
import fr.chevro.dorure.core.CoreException
import fr.chevro.dorure.core.InvitationLink
import fr.chevro.dorure.core.Listener
import fr.chevro.dorure.core.Session
import fr.chevro.dorure.core.join as coreJoin
import fr.chevro.dorure.core.signIn as coreSignIn
import fr.chevro.dorure.core.signUp as coreSignUp
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/** The account of this device, and the work that must outlive a screen. Use it on the main thread. */
class Account(private val context: Context, private val name: String = "account") {
    /** An account that is signed in, with its local store. */
    class Open(
        val client: Client,
        val userId: String,
        val email: String,
        val userName: String,
        internal val subscription: ULong
    )

    // ponytail: the token is plain text in the private storage of the app, like the store beside it.
    // Encrypt both when the threat is a rooted device.
    private val saved = context.getSharedPreferences(name, Context.MODE_PRIVATE)
    private val scope: CoroutineScope = MainScope()

    var open by mutableStateOf<Open?>(null)
        private set

    /** Grows when the store or the connection changed, so the screens read again. */
    var revision by mutableIntStateOf(0)
        private set
    var isOffline by mutableStateOf(false)
        private set

    /** The last sync could not write to this device. */
    var isBroken by mutableStateOf(false)
        private set

    /** What [edit] says. It lives here, so that a rotation keeps the Undo. */
    val snackbars = SnackbarHostState()
    private var showing: Job? = null

    /** The edits wait for each other in the order of the person, and so do their messages. */
    private val edits = Mutex()

    /** The projects that this person sees as a board, on this device. */
    var boards by mutableStateOf(emptySet<String>())
        private set

    /** The task that the add dialog saves. A rotation must not let the person save it again. */
    var adding by mutableStateOf<Deferred<Boolean>?>(null)

    /**
     * Why the core refused that task. The dialog shows it until the person types again.
     * Clear it when a dialog opens, because the last one can go away with its project.
     */
    var addError by mutableStateOf<String?>(null)

    /** The person whose store does not open. The sign-in screen offers to delete it. */
    var damaged by mutableStateOf<String?>(null)
        private set

    /** What the sign-in screens show. */
    var isBusy by mutableStateOf(false)
        private set
    var message by mutableStateOf<String?>(null)
        private set

    /**
     * The invitation that the person uses. It holds a secret, so it stays in memory. While there is
     * one, [message] is about it.
     */
    var invitation by mutableStateOf<InvitationLink?>(null)

    /** The invitation is used, and only the sign-in is left. The sign-in screen resets it. */
    var needsSignIn by mutableStateOf(false)

    /** What the sign-in screen starts with. */
    var lastServer by mutableStateOf(saved.getString("server", null).orEmpty())
        private set
    var lastEmail by mutableStateOf(saved.getString("email", null).orEmpty())
        private set

    init {
        val token = saved.getString("token", null)
        val userId = saved.getString("user", null)
        if (token != null && userId != null) {
            val userName = saved.getString("name", null).orEmpty()
            try {
                start(lastServer, token, userId, lastEmail, userName)
            } catch (error: CoreException) {
                message = error.text()
            }
        }
    }

    private fun folder(userId: String) = File(context.filesDir, "$name/$userId")

    private fun start(
        server: String,
        token: String,
        userId: String,
        email: String,
        userName: String
    ) {
        val folder = folder(userId).apply { mkdirs() }
        val client = try {
            Client.open(File(folder, "dorure.db").path, server, token)
        } catch (error: CoreException.Storage) {
            damaged = userId
            throw error
        }
        val subscription = client.subscribe(object : Listener {
            // It comes on the thread that made the change.
            override fun changed(change: Change) {
                scope.launch {
                    if (open?.client !== client) return@launch
                    isOffline = client.isOffline()
                    isBroken = client.isBroken()
                    revision++
                }
            }
        })
        isOffline = false
        isBroken = false
        damaged = null
        boards = saved.getStringSet("boards-$userId", null).orEmpty().toSet()
        open = Open(client, userId, email, userName, subscription)
    }

    fun showBoard(projectId: String, isBoard: Boolean) {
        val open = open ?: return
        boards = if (isBoard) boards + projectId else boards - projectId
        saved.edit { putStringSet("boards-${open.userId}", boards) }
    }

    /** Without the listener, nothing holds the client, and its store closes. */
    private fun end(open: Open) {
        open.client.unsubscribe(open.subscription)
        showing?.cancel()
        adding = null
        addError = null
        this.open = null
        saved.edit(commit = true) { remove("token") }
    }

    private fun remember(server: String, email: String) {
        // The next start would send the token to the wrong server.
        val isOther = server != lastServer || email != lastEmail
        lastServer = server
        lastEmail = email
        saved.edit {
            if (isOther) remove("token")
            putString("server", server)
            putString("email", email)
        }
    }

    private suspend fun start(session: Session) {
        val user = session.user
        try {
            start(session.serverUrl, session.token, user.id, user.email, user.displayName)
        } catch (error: CoreException.Storage) {
            // A join used the invitation. The sign-in screen has the button that deletes the store.
            remember(session.serverUrl, user.email)
            invitation = null
            needsSignIn = true
            // Nobody will use this session. The store on the disk failed, so this needs none.
            revoke(Client.open(":memory:", session.serverUrl, session.token))
            throw error
        }
        remember(session.serverUrl, user.email)
        // On the disk before the next frame, because the system can end the app at any time.
        saved.edit(commit = true) {
            putString("token", session.token)
            putString("user", user.id)
            putString("name", user.displayName)
        }
        message = null
        invitation = null
    }

    fun signIn(server: String, email: String, password: String) = attempt {
        invitation = null
        start(withContext(Dispatchers.IO) { coreSignIn(server, email, password, deviceName) })
    }

    fun signUp(invitation: InvitationLink, displayName: String, password: String) = attempt {
        val user = withContext(Dispatchers.IO) { coreSignUp(invitation, displayName, password) }
        // The invitation is used up now. If the sign-in fails, the other screen has all it needs.
        remember(invitation.serverUrl, user.email)
        this.invitation = null
        needsSignIn = true
        start(
            withContext(Dispatchers.IO) {
                coreSignIn(invitation.serverUrl, user.email, password, deviceName)
            }
        )
    }

    fun join(invitation: InvitationLink, email: String, password: String) = attempt {
        start(withContext(Dispatchers.IO) { coreJoin(invitation, email, password, deviceName) })
    }

    /** Deletes the store that does not open, also with changes that were not sent. */
    fun deleteDamaged() = attempt {
        val userId = damaged ?: return@attempt
        val isGone = withContext(Dispatchers.IO) { folder(userId).deleteRecursively() }
        if (!isGone) {
            message = "A part of the data is still on this device. Try again."
            return@attempt
        }
        damaged = null
        if (saved.getString("user", null) == userId) saved.edit { remove("token") }
    }

    fun dropInvitation() {
        invitation = null
        message = null
    }

    private fun attempt(work: suspend () -> Unit) {
        if (isBusy) return
        isBusy = true
        message = null
        scope.launch {
            try {
                work()
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                message = error.text()
            } finally {
                isBusy = false
            }
        }
    }

    /**
     * Writes off the main thread. It shows [message] with an Undo, which gets what [work] returned.
     * When the core refuses, it shows why, and the answer is false.
     */
    fun <T> edit(
        message: String? = null,
        undo: Client.(T) -> Unit = {},
        work: Client.() -> T
    ): Deferred<Boolean> = open?.let { edit(it, message, undo, work = work) }
        ?: CompletableDeferred(false)

    /** The save of the add dialog. Its refusal is a message only when the dialog is gone. */
    fun add(work: Client.() -> Unit) {
        val open = open ?: return
        addError = null
        adding =
            edit(open, null, {}, { if (adding != null) addError = it else show(open, it) }, work)
    }

    private fun <T> edit(
        open: Open,
        message: String?,
        undo: Client.(T) -> Unit,
        onRefused: (String) -> Unit = { show(open, it) },
        work: Client.() -> T
    ): Deferred<Boolean> = scope.async {
        edits.withLock {
            try {
                val old = withContext(Dispatchers.IO) { open.client.work() }
                if (message != null) {
                    // The Undo belongs to this account, also when another one is open by then.
                    show(open, message, "Undo") { edit(open, null, {}) { undo(old) } }
                }
                true
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                onRefused(error.text())
                false
            }
        }
    }

    private fun show(
        open: Open,
        message: String,
        action: String? = null,
        onAction: () -> Unit = {}
    ) {
        if (this.open !== open) return
        // The last change matters most, so no other message stays or waits.
        showing?.cancel()
        showing = scope.launch {
            val answer = snackbars.showSnackbar(message, action, duration = SnackbarDuration.Long)
            if (answer == SnackbarResult.ActionPerformed) onAction()
        }
    }

    /** Keeps the store up to date until the caller cancels it or the session ends. */
    suspend fun sync(open: Open) {
        val network = context.getSystemService(ConnectivityManager::class.java)
        // Android calls it at once when there is a network, which also covers a return to the app.
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = open.client.wake()

            override fun onLost(network: Network) = open.client.wake()
        }
        network.registerDefaultNetworkCallback(callback)
        try {
            withContext(Dispatchers.IO) { open.client.run() }
        } catch (_: CoreException.Unauthorized) {
            // A sign-out ends the session too.
            if (this.open === open) {
                // The store stays, with the changes that were not sent. The next sign-in opens it.
                end(open)
                message = "Your session ended. Sign in again."
            }
        } finally {
            network.unregisterNetworkCallback(callback)
        }
    }

    /** Deletes the store, also with changes that were not sent. */
    fun signOut() {
        val open = open ?: return
        end(open)
        message = null
        // A sign-in must not open the store while this deletes it.
        isBusy = true
        scope.launch {
            try {
                open.client.stop()
                withContext(Dispatchers.IO) {
                    // First, because the app can end while the server does not answer.
                    if (!folder(open.userId).deleteRecursively()) {
                        Log.e("Dorure", "A part of the store is still on this device")
                    }
                }
                revoke(open.client)
            } finally {
                isBusy = false
            }
        }
    }

    private suspend fun revoke(client: Client) = withContext(Dispatchers.IO) {
        try {
            withTimeoutOrNull(5_000) { client.signOut() }
        } catch (error: CoreException) {
            // Without a connection, the session stays in the list of tokens.
            Log.w("Dorure", "The server did not end the session", error)
        }
    }

    private val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}"
}

fun Exception.text(): String = when (this) {
    is CoreException.Refused -> detail.replaceFirstChar { it.uppercase() } + "."

    is CoreException.NotFound -> "This is gone. Someone deleted it."

    is CoreException.Offline ->
        "The server does not answer. Check its address and your connection."

    is CoreException.Server -> "The server has a problem. Try again later."

    is CoreException.Storage -> "This device cannot open your data: $detail."

    else -> "Something went wrong: $message"
}
