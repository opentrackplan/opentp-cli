package com.example.consumer

import com.example.generic.Analytics

fun invalid(client: Analytics, web: com.example.web.Analytics) {
    client.auth.login()
    client.auth.login(Analytics.AuthLogin.AuthMethod.SMS)
    client.auth.login("phone")
    client.auth.login(Analytics.AuthLogin.AuthMethod.EMAIL, eventName = "login")
    client.onboarding.stepView(1, methods = listOf(123))
    web.onboarding.stepView(1)
}
