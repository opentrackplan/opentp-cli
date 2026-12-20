import opentp.generated.Analytics
import opentp.generated.Analytics.Types.AuthMethod
import opentp.generated.Analytics.Types.SocialAuthMethod
import opentp.generated.Analytics.Types.Product
import opentp.generated.Analytics.Types.Currency
import opentp.generated.Analytics.Types.ProfileSavePreferences

fun main() {
    copied()
    val hits = mutableListOf<Pair<String, Map<String, Any>>>()
    val analytics = Analytics { key, hit -> hits.add(key to hit) }
    val method = AuthMethod.GOOGLE
    check(analytics.auth.login(authMethod = method))
    check(analytics.auth.signup(authMethod = method))
    check(analytics.auth.social(authMethod = SocialAuthMethod.APPLE))
    check(hits.map { it.first } == listOf("auth::login", "auth::signup", "auth::social"))
    check(hits.map { it.second["auth_method"] } == listOf("google", "google", "apple"))
    check(hits.map { it.second["event_name"] } == listOf("login", "sign_up", "social_login"))
    check(analytics.checkout.purchase("T1", 25.0, Currency.USD, listOf(
        Product("P42", 10.0, 2, "M"), Product("P43", 5.0, 1)
    )))
    check(hits.last().second == mapOf(
        "application_id" to "shop", "event_name" to "purchase", "currency" to "USD",
        "transaction_id" to "T1", "amount" to 25.0, "items" to listOf(
            mapOf("product_id" to "P42", "price" to 10.0, "quantity" to 2L, "variant" to "M"),
            mapOf("product_id" to "P43", "price" to 5.0, "quantity" to 1L)
        )))
    check(!analytics.checkout.purchase("T2", 0.0, Currency.USD, listOf(Product("P", Double.NaN, 1))))
    check(hits.size == 4)
    check(analytics.profile.save())
    check(!hits.last().second.containsKey("preferences"))
    check(analytics.profile.save(ProfileSavePreferences("en", emptyList())))
    check(hits.last().second["preferences"] == mapOf("locale" to "en", "tags" to emptyList<String>()))
}
