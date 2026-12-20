package com.example.consumer

import android.os.Bundle
import com.example.firebase.Analytics
import com.google.firebase.analytics.FirebaseAnalytics
import org.json.JSONObject
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], manifest = Config.NONE)
class FirebaseTest {
    // Requires the real public SDK constructor to compile. Never initialize an SDK.
    fun client(sdk: FirebaseAnalytics): Analytics = Analytics(sdk)

    @Suppress("DEPRECATION")
    @Test
    fun firebaseDelivery() {
        val hits = mutableListOf<Pair<String, Bundle>>()
        val api = Analytics { name, params -> hits.add(name to params) }
        val method = Analytics.Types.AuthMethod.GOOGLE
        check(api.auth.login(method))
        check(api.auth.signup(method))
        check(hits.map { it.first } == listOf("login", "sign_up"))
        check(hits.all { it.second.getString("method") == "google" && it.second.keySet() == setOf("method", "application_id") })
        val p = Analytics.Types.Product("P42", 10.0, 2, "M")
        val q = Analytics.Types.Product("P43", 5.0, 1)
        fun purchase(items: List<Analytics.Types.Product>, id: String = "T1", value: Double = 25.0) =
            api.checkout.purchase(id, value, Analytics.Types.Currency.USD, items)
        check(purchase(listOf(p, q)))
        val (key, params) = hits.last()
        check(key == "purchase")
        check(params.keySet() == setOf("transaction_id", "currency", "application_id", "value", "items"))
        check(params.getString("transaction_id") == "T1" && params.getString("application_id") == "shop")
        check(params.getString("currency") == "USD" && params.getDouble("value") == 25.0)
        val items = checkNotNull(params.getParcelableArray("items")).map { it as Bundle }
        check(items.size == 2)
        check(items[0].keySet() == setOf("item_id", "price", "quantity", "item_variant"))
        check(items[1].keySet() == setOf("item_id", "price", "quantity"))
        check(items[0].getString("item_variant") == "M")
        check(items.map { it.getString("item_id") } == listOf("P42", "P43"))
        check(items.map { it.getLong("quantity") } == listOf(2L, 1L))
        check(items.map { it.getDouble("price") } == listOf(10.0, 5.0))
        fun row(bundle: Bundle) = bundle.keySet().filter { it != "items" }.associateWith { bundle.get(it) }
        val capture = mapOf("method" to "logEvent", "args" to listOf(key, row(params) + ("items" to items.map { row(it) })))
        File(checkNotNull(System.getenv("OPENTP_FIREBASE_CAPTURE"))).writeText(JSONObject(capture).toString())
        check(purchase(List(200) { q }, value = 0.0))
        check(!purchase(List(201) { p }))
        check(!purchase(emptyList()))
        check(!purchase(listOf(p), ""))
        check(!purchase(listOf(p.copy(productId = ""))))
        check(!purchase(listOf(p.copy(price = Double.NaN))))
        check(hits.size == 4)
    }
}
