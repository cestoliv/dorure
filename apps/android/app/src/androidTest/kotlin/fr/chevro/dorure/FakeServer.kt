package fr.chevro.dorure

import java.io.BufferedReader
import java.net.ServerSocket
import java.net.Socket
import java.time.Instant
import java.time.LocalDate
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

/** The ids of the fake server end with a number: 1 is the workspace and 2 is Olive. */
fun uuid(number: Int) = "00000000-0000-0000-0000-%012d".format(number)

private const val WRITTEN =
    """"created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-01T00:00:00Z""""

/** A task as the server sends it. The tasks of a list have the order of their [position]. */
fun task(
    number: Int,
    title: String,
    due: LocalDate? = null,
    dueTime: Instant? = null,
    start: LocalDate? = null,
    parent: Int? = null,
    project: Int? = null,
    status: String = "todo",
    assignee: Int = 2,
    delegate: Int? = null,
    label: Int? = null,
    position: Int = number
): String {
    fun text(value: Any?) = value?.let { "\"$it\"" }
    val labels = listOfNotNull(text(label?.let(::uuid)))
    return """{"id":"${uuid(number)}","workspace_id":"${uuid(1)}",
        "project_id":${text(project?.let(::uuid))},"parent_task_id":${text(parent?.let(::uuid))},
        "title":"$title","description_md":"","priority":4,"start_date":${text(start)},"start_time":null,
        "due_date":${text(due)},"due_time":${text(dueTime)},"status":"$status",
        "close_reason":null,"closed_at":null,"closed_by":null,"assignee_id":"${uuid(assignee)}",
        "delegate_id":${text(delegate?.let(::uuid))},"label_ids":$labels,
        "position":"${"a%03d1".format(position)}","created_by":"${uuid(2)}",$WRITTEN,
        "out_of_scope_label_ids":[]}"""
}

fun project(number: Int, name: String, parent: Int? = null) =
    """{"id":"${uuid(number)}","workspace_id":"${uuid(1)}",
    "parent_id":${parent?.let { "\"${uuid(it)}\"" }},"name":"$name",
    "color":"teal","icon":"device-mobile","position":"a0","archived_at":null,$WRITTEN}"""

/** Without a [scope], the label is for the whole workspace. */
fun label(number: Int, name: String, scope: Int? = null) =
    """{"id":"${uuid(number)}","workspace_id":"${uuid(1)}","name":"$name","color":null,
    "prompt":"","scope_project_ids":[${scope?.let { "\"${uuid(it)}\"" }.orEmpty()}],$WRITTEN}"""

fun bot(number: Int, name: String) =
    """{"id":"${uuid(number)}","workspace_id":"${uuid(1)}","name":"$name","icon":"hammer",
    "color":"purple","webhook_url":null,"ack_timeout_minutes":5,"max_concurrent_runs":3,
    "deactivated_at":null,$WRITTEN}"""

fun member(number: Int, name: String) =
    """{"id":"${uuid(number)}","user_id":"${uuid(number + 1000)}","email":"m$number@example.com",
    "display_name":"$name","role":"member","created_at":"2026-01-01T00:00:00Z",
    "deactivated_at":null}"""

fun comment(number: Int, task: Int, author: Int = 2) =
    """{"id":"${uuid(number)}","workspace_id":"${uuid(1)}","task_id":"${uuid(task)}",
    "author_id":"${uuid(author)}","body_md":"Hello","created_at":"2026-01-01T00:00:00Z",
    "edited_at":null}"""

/**
 * A run that waits for an answer to the comment [question]. Its task is In progress and delegated
 * to its bot, because any other change of the task ends it.
 */
fun run(number: Int, task: Int, bot: Int, question: Int) =
    """{"id":"${uuid(number)}","workspace_id":"${uuid(1)}","task_id":"${uuid(task)}",
    "bot_id":"${uuid(bot)}","state":"awaiting_input","error":null,
    "question_comment_id":"${uuid(question)}",
    "choices":[],"answer_comment_id":null,"created_at":"2026-01-01T00:00:00Z",
    "dispatched_at":"2026-01-01T00:00:00Z","delivered_at":"2026-01-01T00:00:00Z",
    "ack_by":null,"acknowledged_at":"2026-01-01T00:00:00Z",
    "started_at":"2026-01-01T00:00:00Z","ended_at":null}"""

/** The few answers that sign-in and a first pull need. It has no socket, so `run` stays offline. */
class FakeServer : AutoCloseable {
    private val listener = ServerSocket(0)
    val url = "http://127.0.0.1:${listener.localPort}"

    /** The paths that the app called. */
    val calls = CopyOnWriteArrayList<String>()

    @Volatile var isSessionLive = true

    @Volatile var answersPulls = true

    /** What a pull has, by the name of its field, such as `tasks`. */
    @Volatile var rows = mapOf<String, List<String>>()

    private fun rows(field: String) = rows[field].orEmpty().joinToString(",")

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

        path == "/v1/auth/accept-invitation" -> 200 to WORKSPACE

        path == "/v1/sync/pull" && answersPulls ->
            200 to """{"cursor":"1","time":"0000000000000000",
                "removed_workspace_ids":[],"workspaces":[{"workspace":$WORKSPACE,
                "actor_id":"00000000-0000-0000-0000-000000000002","full":true,
                "members":[${(listOf(MEMBER) + rows["members"].orEmpty()).joinToString(",")}],
                "bots":[${rows("bots")}],"projects":[${rows("projects")}],
                "labels":[${rows("labels")}],"tasks":[${rows("tasks")}],"links":[],
                "comments":[${rows("comments")}],"runs":[${rows("runs")}],"deleted":[]}]}"""

        else -> 503 to ""
    }

    override fun close() = listener.close()
}
