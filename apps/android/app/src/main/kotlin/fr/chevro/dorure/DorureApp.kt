package fr.chevro.dorure

import android.app.Application

class DorureApp : Application() {
    /** It lives as long as the process, so that a rotation does not end a sign-in. */
    val account by lazy { Account(this) }
    val updates by lazy { Updates(this) }
}
