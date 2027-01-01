package fr.chevro.dorure

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.rememberNavController
import fr.chevro.dorure.core.InvitationLink
import fr.chevro.dorure.core.forgotPassword
import fr.chevro.dorure.core.parseInvitation
import fr.chevro.dorure.design.DorureTextStyles
import fr.chevro.dorure.design.DorureTheme
import fr.chevro.dorure.design.Spacing
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The server refuses a shorter one. */
private const val PASSWORD_LENGTH = 12

@Composable
fun SignedOut(account: Account) {
    val navigation = rememberNavController()
    // Two screens share them. They change with a sign-up that could not sign in.
    val server = rememberSaveable(account.lastServer) { mutableStateOf(account.lastServer) }
    val email = rememberSaveable(account.lastEmail) { mutableStateOf(account.lastEmail) }
    LaunchedEffect(account.needsSignIn) {
        if (account.needsSignIn) {
            navigation.popBackStack("login", inclusive = false)
            account.needsSignIn = false
        }
    }
    NavHost(navigation, startDestination = "login") {
        composable("login") {
            // Back leaves the invitation and its error. Not during the gesture, which can be cancelled.
            LifecycleResumeEffect(Unit) {
                if (account.invitation != null) account.dropInvitation()
                onPauseOrDispose {}
            }
            LoginScreen(account, server, email, {
                navigation.navigate("forgot") { launchSingleTop = true }
            }) {
                account.dropInvitation()
                navigation.navigate("invitation") { launchSingleTop = true }
            }
        }
        composable("forgot") { ForgotScreen(server, email) }
        composable("invitation") { InvitationScreen(account) }
    }
}

@Composable
private fun LoginScreen(
    account: Account,
    serverState: MutableState<String>,
    emailState: MutableState<String>,
    onForgot: () -> Unit,
    onInvitation: () -> Unit
) {
    var server by serverState
    var email by emailState
    var isDeleting by rememberSaveable { mutableStateOf(false) }
    // Not saved, because Android writes the saved state to the disk.
    var password by remember { mutableStateOf("") }
    val isReady = !account.isBusy && server.isNotBlank() && email.isNotBlank() &&
        password.isNotEmpty()
    val submit = { if (isReady) account.signIn(server, email, password) }
    Form("Sign in to Dorure") {
        Field(
            "Server",
            server,
            { server = it },
            "login-server",
            placeholder = "dorure.example.com",
            keyboard = KeyboardType.Uri
        )
        Field(
            "Email",
            email,
            { email = it },
            "login-email",
            keyboard = KeyboardType.Email,
            content = ContentType.Username
        )
        Field(
            "Password",
            password,
            { password = it },
            "login-password",
            keyboard = KeyboardType.Password,
            content = ContentType.Password,
            onDone = submit
        )
        Message(account.message.takeIf { account.invitation == null }, "login-error")
        Button(
            submit,
            Modifier
                .fillMaxWidth()
                .testTag("login-submit"),
            enabled = isReady
        ) { Text(if (account.isBusy) "One moment" else "Sign in") }
        if (account.damaged != null) {
            TextButton(
                { isDeleting = true },
                Modifier
                    .fillMaxWidth()
                    .testTag("login-delete-data"),
                enabled = !account.isBusy
            ) { Text("Delete the data on this device…", color = DorureTheme.colors.error) }
        }
        TextButton(
            onForgot,
            Modifier
                .fillMaxWidth()
                .testTag("login-forgot"),
            enabled = !account.isBusy
        ) { Text("Forgot your password?") }
        TextButton(
            onInvitation,
            Modifier
                .fillMaxWidth()
                .testTag("login-invitation"),
            enabled = !account.isBusy
        ) { Text("I have an invitation") }
    }
    if (isDeleting && account.damaged != null) {
        ConfirmDialog(
            "Delete the data on this device?",
            "Changes that are not on the server yet will be lost. When the device is full, free " +
                "some space first.",
            "Delete",
            "delete-data-confirm",
            onCancel = { isDeleting = false }
        ) {
            isDeleting = false
            account.deleteDamaged()
        }
    }
}

/** The link in the mail opens a page of the server, so the app only asks for the mail. */
@Composable
private fun ForgotScreen(serverState: MutableState<String>, emailState: MutableState<String>) {
    var server by serverState
    var email by emailState
    var isSent by rememberSaveable { mutableStateOf(false) }
    var isBusy by remember { mutableStateOf(false) }
    var error by rememberSaveable { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val isReady = !isBusy && !isSent && server.isNotBlank() && email.isNotBlank()
    val submit = {
        if (isReady) {
            isBusy = true
            error = null
            scope.launch {
                try {
                    withContext(Dispatchers.IO) { forgotPassword(server, email) }
                    isSent = true
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (failure: Exception) {
                    error = failure.text()
                } finally {
                    isBusy = false
                }
            }
        }
    }
    Form("Reset your password") {
        Field(
            "Server",
            server,
            { server = it },
            "forgot-server",
            placeholder = "dorure.example.com",
            keyboard = KeyboardType.Uri
        )
        Field(
            "Email",
            email,
            { email = it },
            "forgot-email",
            keyboard = KeyboardType.Email,
            content = ContentType.Username,
            onDone = submit
        )
        Message(error, "forgot-error")
        if (isSent) {
            Message(
                "If this address has an account, it gets a mail with a link. Open the link to " +
                    "choose a new password, then sign in here.",
                "forgot-sent",
                DorureTheme.colors.text
            )
        } else {
            Button(
                submit,
                Modifier
                    .fillMaxWidth()
                    .testTag("forgot-submit"),
                enabled = isReady
            ) { Text(if (isBusy) "One moment" else "Send the link") }
        }
    }
}

@Composable
private fun InvitationScreen(account: Account) {
    // The link holds a secret that makes an account, so it is not saved either.
    var link by remember { mutableStateOf("") }
    var linkError by remember { mutableStateOf<String?>(null) }
    val known = account.invitation
    if (known != null) {
        Choices(account, known)
        return
    }
    val submit = {
        try {
            account.invitation = parseInvitation(link)
            linkError = null
        } catch (error: Exception) {
            linkError = error.text()
        }
    }
    Form("Use an invitation") {
        Text(
            "Copy the link from the mail that invites you, and paste it here.",
            color = DorureTheme.colors.textSecondary,
            style = DorureTextStyles.body
        )
        Field(
            "Invitation link",
            link,
            { link = it },
            "invitation-link",
            keyboard = KeyboardType.Uri,
            onDone = submit
        )
        Message(linkError, "invitation-error")
        Button(
            submit,
            Modifier
                .fillMaxWidth()
                .testTag("invitation-continue"),
            enabled = link.isNotBlank()
        ) { Text("Continue") }
    }
}

@Composable
private fun Choices(account: Account, invitation: InvitationLink) {
    var name by rememberSaveable { mutableStateOf("") }
    var newPassword by remember { mutableStateOf("") }
    var email by rememberSaveable { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    // The server can make the account or the session before the answer comes, so Back waits for it.
    BackHandler(account.isBusy) {}
    val canSignUp = !account.isBusy && name.isNotBlank() &&
        newPassword.codePointCount(0, newPassword.length) >= PASSWORD_LENGTH
    val canJoin = !account.isBusy && email.isNotBlank() && password.isNotEmpty()
    val signUp = { if (canSignUp) account.signUp(invitation, name, newPassword) }
    val join = { if (canJoin) account.join(invitation, email, password) }
    // Without encryption, the scheme shows.
    Form("You are invited to ${invitation.serverUrl.removePrefix("https://")}") {
        Message(account.message, "invitation-error")
        Heading("Create an account")
        Field(
            "Name",
            name,
            { name = it },
            "invitation-name",
            content = ContentType.PersonFullName,
            capitalization = KeyboardCapitalization.Words
        )
        Field(
            "Password, $PASSWORD_LENGTH characters or more",
            newPassword,
            { newPassword = it },
            "invitation-new-password",
            keyboard = KeyboardType.Password,
            content = ContentType.NewPassword,
            onDone = signUp
        )
        Button(
            signUp,
            Modifier
                .fillMaxWidth()
                .testTag("invitation-sign-up"),
            enabled = canSignUp
        ) { Text(if (account.isBusy) "One moment" else "Create an account") }
        Heading("I have an account")
        Field(
            "Email",
            email,
            { email = it },
            "invitation-email",
            keyboard = KeyboardType.Email,
            content = ContentType.Username
        )
        Field(
            "Password",
            password,
            { password = it },
            "invitation-password",
            keyboard = KeyboardType.Password,
            content = ContentType.Password,
            onDone = join
        )
        OutlinedButton(
            join,
            Modifier
                .fillMaxWidth()
                .testTag("invitation-join"),
            enabled = canJoin
        ) { Text(if (account.isBusy) "One moment" else "Sign in and join") }
    }
}

@Composable
private fun Form(title: String, content: @Composable ColumnScope.() -> Unit) {
    Column(
        Modifier
            .fillMaxSize()
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(Spacing.screen),
        verticalArrangement = Arrangement.spacedBy(Spacing.lg, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        Column(
            Modifier.widthIn(max = 420.dp),
            verticalArrangement = Arrangement.spacedBy(Spacing.lg)
        ) {
            Text(
                title,
                Modifier.semantics { heading() },
                color = DorureTheme.colors.text,
                style = DorureTextStyles.largeTitle
            )
            content()
        }
    }
}

@Composable
private fun Heading(text: String) {
    Text(
        text,
        Modifier
            .padding(top = Spacing.xl)
            .semantics { heading() },
        color = DorureTheme.colors.text,
        style = DorureTextStyles.title
    )
}

@Composable
private fun Message(text: String?, tag: String, color: Color = DorureTheme.colors.error) {
    if (text == null) return
    // The button can be far below, and the keyboard can cover the rest.
    val requester = remember { BringIntoViewRequester() }
    LaunchedEffect(text) { requester.bringIntoView() }
    Text(
        text,
        Modifier
            .bringIntoViewRequester(requester)
            .testTag(tag)
            .semantics { liveRegion = LiveRegionMode.Polite },
        color = color,
        style = DorureTextStyles.body
    )
}

/** With [onDone], it is the last field of its form. */
@Composable
private fun Field(
    label: String,
    value: String,
    onChange: (String) -> Unit,
    tag: String,
    placeholder: String? = null,
    keyboard: KeyboardType = KeyboardType.Text,
    content: ContentType? = null,
    capitalization: KeyboardCapitalization = KeyboardCapitalization.None,
    onDone: (() -> Unit)? = null
) {
    OutlinedTextField(
        value,
        onChange,
        Modifier
            .fillMaxWidth()
            .testTag(tag)
            .semantics { if (content != null) contentType = content },
        label = { Text(label) },
        placeholder = placeholder?.let { { Text(it) } },
        singleLine = true,
        visualTransformation = if (keyboard == KeyboardType.Password) {
            PasswordVisualTransformation()
        } else {
            VisualTransformation.None
        },
        keyboardOptions = KeyboardOptions(
            capitalization = capitalization,
            autoCorrectEnabled = false,
            keyboardType = keyboard,
            imeAction = if (onDone == null) ImeAction.Next else ImeAction.Done
        ),
        keyboardActions = KeyboardActions(onDone = { onDone?.invoke() })
    )
}
