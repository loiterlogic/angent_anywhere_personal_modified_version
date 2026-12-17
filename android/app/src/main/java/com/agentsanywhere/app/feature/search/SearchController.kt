package com.agentsanywhere.app.feature.search

import com.agentsanywhere.app.api.SearchApi
import com.agentsanywhere.app.api.SearchResults
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What the search screen shows for the last submitted term. */
internal data class SearchState(
    val loading: Boolean = false,
    val results: SearchResults? = null,
    val error: Boolean = false,
)

/**
 * Global search over the Server's `/search` endpoint. Reads the server URL and
 * token per request, like [com.agentsanywhere.app.feature.tasks.TasksController],
 * so a changed login never leaks a result from another account.
 */
internal class SearchController(
    private val api: SearchApi,
    private val store: AuthSessionReader,
) {
    suspend fun search(query: String): Result<SearchResults> = withContext(Dispatchers.IO) {
        try {
            val serverUrl = store.readServerUrl()
            val token = store.readAccessToken()
            check(serverUrl.isNotBlank() && token.isNotBlank()) { "Sign in to search." }
            Result.success(api.search(serverUrl, token, query))
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Result.failure(error)
        }
    }
}
