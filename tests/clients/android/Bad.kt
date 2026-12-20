package com.example.consumer

import com.example.generic.Analytics

fun invalid(client: Analytics, web: com.example.web.Analytics, large: com.example.limits.Analytics) {
    client.auth.login()
    client.auth.login(Analytics.AuthLogin.AuthMethod.SMS)
    client.auth.login("phone")
    client.auth.login(Analytics.AuthLogin.AuthMethod.EMAIL, eventName = "login")
    client.onboarding.stepView(1, methods = listOf(123))
    web.onboarding.stepView(1)
    large.auth.login(com.example.limits.Analytics.OnboardingStepView.Methods.EMAIL)
}
fun invalidFirebase(client: com.example.firebase.Analytics) {
    client.auth.social(com.example.firebase.Analytics.Types.AuthMethod.GOOGLE)
    client.auth.social(com.example.firebase.Analytics.Types.SocialAuthMethod.EMAIL)
    client.checkout.purchase("T", 25.0, com.example.firebase.Analytics.Types.Currency.USD, listOf("P"))
}
