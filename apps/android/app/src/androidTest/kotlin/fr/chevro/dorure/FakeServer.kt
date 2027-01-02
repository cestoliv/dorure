package fr.chevro.dorure

import java.io.BufferedReader
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.concurrent.thread

private const val OLIVE =
    """{"id":"00000000-0000-0000-0000-000000000003","email":"olive@example.com",
    "display_name":"Olive","is_admin":false,"email_verified":true}"""

private const val WORKSPACE =
    """{"id":"00000000-0000-0000-0000-000000000001","name":"Personal","kind":"personal",
    "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z"}"""

private const val MEMBER =
    """{"id":"00000000-0000-0000-0000-000000000002",
    "user_id":"00000000-0000-0000-0000-000000000003","email":"olive@example.com",
    "display_name":"Olive","role":"owner","created_at":"2026-01-01T00:00:00Z",
    "deactivated_at":null}"""

const val PASSWORD = "correct horse battery"

/** The few answers that sign-in and a first pull need. It has no socket, so `run` stays offline. */
class FakeServer : AutoCloseable {
    private val listener = ServerSocket(0)
    val url = "http://127.0.0.1:${listener.localPort}"

    /** The paths that the app called. */
    val calls = CopyOnWriteArrayList<String>()

    @Volatile var isSessionLive = true

    @Volatile var answersPulls = true

    init {
        thread(isDaemon = true) {
            while (!listener.isClosed) {
                val socket = runCatching { listener.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { runCatching { socket.use(::serve) } }
            }
        }
    }

    private fun serve(socket: Socket) {
        val reader = socket.getInputStream().bufferedReader()
        val path = (reader.readLine() ?: return).split(" ")[1].substringBefore("?")
        val body = readBody(reader)
        calls += path
        val (status, answer) = answer(path, body)
        socket.getOutputStream().write(
            (
                "HTTP/1.1 $status X\r\nContent-Type: application/json\r\n" +
                    "Content-Length: ${answer.length}\r\nConnection: close\r\n\r\n$answer"
                ).toByteArray()
        )
    }

    private fun readBody(reader: BufferedReader): String {
        var length = 0
        while (true) {
            val line = reader.readLine().orEmpty()
            if (line.isEmpty()) break
            if (line.startsWith("content-length:", ignoreCase = true)) {
                length = line.substringAfter(":").trim().toInt()
            }
        }
        return String(CharArray(length) { reader.read().toChar() })
    }

    private fun answer(path: String, body: String): Pair<Int, String> = when {
        path == "/v1/auth/sign-in" && PASSWORD in body ->
            201 to """{"secret":"dst_test","user":$OLIVE}"""

        path == "/v1/auth/sign-in" ->
            401 to """{"code":"invalid_credentials",
                "message":"the email or the password is wrong"}"""

        path == "/v1/auth/sign-up" -> 201 to OLIVE

        path == "/v1/auth/sign-out" -> 204 to ""

        path == "/v1/auth/forgot-password" -> 204 to ""

        !isSessionLive -> 401 to """{"code":"unauthorized","message":"sign in to continue"}"""

        path == "/v1/me/settings" -> 200 to """{"time_zone":"UTC"}"""

        path == "/v1/auth/accept-invitation" -> 200 to WORKSPACE

        path == "/v1/sync/pull" && answersPulls ->
            200 to """{"cursor":"1","time":"0000000000000000",
                "removed_workspace_ids":[],"workspaces":[{"workspace":$WORKSPACE,
                "actor_id":"00000000-0000-0000-0000-000000000002","full":true,"members":[$MEMBER],
                "bots":[],"projects":[],"labels":[],"tasks":[],"links":[],"comments":[],
                "deleted":[]}]}"""

        else -> 503 to ""
    }

    override fun close() = listener.close()
}
