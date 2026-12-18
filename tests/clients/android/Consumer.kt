package com.example.consumer

import com.example.analytics.Analytics as SelfClient
import com.example.structured.Analytics as StructuredClient
import com.example.convert.Analytics as ConvertClient
import com.example.limits.Analytics as LargeClient
import com.example.limits.Analytics.AuthLogin.AuthMethod as LargeMethod
import com.example.generic.Analytics as GenericClient
import com.snowplowanalytics.snowplow.event.Event
import com.snowplowanalytics.snowplow.event.SelfDescribing
import com.snowplowanalytics.snowplow.event.Structured
import org.json.JSONObject
// Insert copied imports

private fun record(event: Event): Map<String, Any> {
    val result = linkedMapOf<String, Any>()
    when (event) {
        is SelfDescribing -> result["event"] = event.eventData.map
        is Structured -> {
            result["category"] = event.category
            result["action"] = event.action
            event.label?.let { result["label"] = it }
            event.property?.let { result["property"] = it }
            event.value?.let { result["value"] = it }
        }
        else -> error("Unexpected event")
    }
    if (event.entities.isNotEmpty()) result["context"] = event.entities.map { it.map }
    return result
}

fun capture(): String {
    val calls = listOf("self", "structured", "generic", "conversion").associateWith { mutableListOf<Map<String, Any>>() }
    var locale: String? = "en"
    var reads = 0
    val self = SelfClient(send = { calls.getValue("self").add(record(it)) }) {
        reads++
        SelfClient.AppFields(locale)
    }
    val structured = StructuredClient(send = { calls.getValue("structured").add(record(it)) }) {
        reads++
        StructuredClient.AppFields(locale)
    }
    val generic = GenericClient(send = { key, payload ->
        calls.getValue("generic").add(mapOf("key" to key, "payload" to payload))
    }) {
        reads++
        GenericClient.AppFields(locale)
    }
    check(self.auth.login(SelfClient.AuthLogin.AuthMethod.EMAIL, "blue"))
    check(structured.auth.login(StructuredClient.AuthLogin.AuthMethod.EMAIL, "blue"))
    check(generic.auth.login(GenericClient.AuthLogin.AuthMethod.EMAIL, "blue"))
    locale = null
    check(self.auth.login(SelfClient.AuthLogin.AuthMethod.PHONE))
    check(structured.auth.login(StructuredClient.AuthLogin.AuthMethod.PHONE))
    check(generic.auth.login(GenericClient.AuthLogin.AuthMethod.PHONE))
    check(self.onboarding.stepView(0, false, listOf(SelfClient.OnboardingStepView.Methods.GOOGLE, SelfClient.OnboardingStepView.Methods.EMAIL)))
    check(structured.onboarding.stepView(0, false, listOf(StructuredClient.OnboardingStepView.Methods.GOOGLE, StructuredClient.OnboardingStepView.Methods.EMAIL)))
    check(generic.onboarding.stepView(0, false, listOf(GenericClient.OnboardingStepView.Methods.GOOGLE, GenericClient.OnboardingStepView.Methods.EMAIL)))
    check(reads == 9)
    val converted = ConvertClient(send = { calls.getValue("conversion").add(record(it)) })
    check(converted.auth.login(ConvertClient.AuthLogin.AuthMethod.EMAIL, "12.5"))
    check(!converted.auth.login(ConvertClient.AuthLogin.AuthMethod.EMAIL, "n/a"))
    check(converted.onboarding.stepView(0, false, listOf(ConvertClient.OnboardingStepView.Methods.PHONE, ConvertClient.OnboardingStepView.Methods.EMAIL)))
    val values = mutableListOf<Any>()
    val large = LargeClient(send = { key, payload ->
        when (key) {
            "auth::login" -> values.add(payload.getValue("auth_method"))
            "onboarding::step_view" -> values.add(payload.getValue("methods"))
            else -> error("Unexpected key")
        }
    })
    for (method in listOf(LargeMethod.EMAIL, LargeMethod.METHOD_4095, LargeMethod.METHOD_4096)) {
        check(large.auth.login(method))
    }
    check(large.onboarding.stepView(1, methods = listOf(
        LargeClient.OnboardingStepView.Methods.METHOD_4096, LargeClient.OnboardingStepView.Methods.EMAIL
    )))
    check(values == listOf("email", "method_4095", "method_4096", listOf("method_4096", "email")))
    val examples = mutableListOf<Map<String, Any>>()
    run {
        val analytics = SelfClient(send = { examples.add(record(it)) })
        // Insert tracker calls
    }
    run {
        val analytics = opentp.generated.Analytics(send = { key, payload ->
            examples.add(mapOf("key" to key, "payload" to payload))
        })
        // Insert unbound calls
        check(!analytics.draft(amount = Double.NaN))
        check(!analytics.draft(rates = listOf(Double.POSITIVE_INFINITY)))
    }
    return JSONObject(calls + ("snippets" to examples)).toString()
}

fun main() = println(capture())
