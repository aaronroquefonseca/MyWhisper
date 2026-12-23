package com.mywhisper.mobile

import android.app.LocaleManager
import android.content.Context
import android.content.res.Configuration
import android.os.Build
import android.os.LocaleList
import androidx.annotation.StringRes

/**
 * [Context.getString] in the language chosen for this app. Android does not
 * update a service that is already running when the user changes that language
 * in system settings, so the button and notifications would keep the old one.
 */
internal fun Context.appString(@StringRes id: Int, vararg args: Any): String {
    val localized = if (Build.VERSION.SDK_INT >= 33) {
        val chosen = getSystemService(LocaleManager::class.java)?.applicationLocales ?: LocaleList.getEmptyLocaleList()
        // Empty means "same as the phone": the application locale may still be the old choice.
        val wanted = if (chosen.isEmpty) getSystemService(LocaleManager::class.java)?.systemLocales ?: chosen else chosen
        if (wanted.isEmpty || wanted == resources.configuration.locales) this
        else createConfigurationContext(Configuration(resources.configuration).apply { setLocales(wanted) })
    } else {
        this
    }
    return if (args.isEmpty()) localized.getString(id) else localized.getString(id, *args)
}
