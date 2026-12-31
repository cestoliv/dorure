package fr.chevro.dorure

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import fr.chevro.dorure.design.DorureTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            DorureTheme {
                var showsLicences by rememberSaveable { mutableStateOf(false) }
                BackHandler(showsLicences) { showsLicences = false }
                if (showsLicences) LicencesScreen() else SmokeScreen { showsLicences = true }
            }
        }
    }
}
