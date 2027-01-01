package fr.chevro.dorure

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import fr.chevro.dorure.design.DorureTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val app = application as DorureApp
        // Not after a rotation. A new process can have a saved state too.
        if (savedInstanceState == null || !app.updates.hasChecked) app.updates.check()
        setContent {
            DorureTheme {
                Dorure(app.account)
                UpdateDialog(app.updates)
            }
        }
    }
}

@Composable
fun Dorure(account: Account) {
    val open = account.open
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(open, lifecycle) {
        open ?: return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { account.sync(open) }
    }
    Box(
        Modifier
            .fillMaxSize()
            .background(DorureTheme.colors.background)
            .semantics { testTagsAsResourceId = true }
    ) {
        if (open == null) SignedOut(account) else Shell(account, open)
    }
}
