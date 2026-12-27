use party_media::{
    MAX_QUERY_CHARS, MAX_SEARCH_LIMIT, MIN_SEARCH_LIMIT, MediaError, SearchRequest, ValidatedSearch,
};

#[test]
fn search_request_validate_trims_query_and_enforces_limit_bounds() {
    let request = SearchRequest::new("  daft punk  ", 5);
    assert_eq!(
        request.validate().expect("valid request"),
        ValidatedSearch {
            query: "daft punk".to_owned(),
            limit: 5,
        }
    );

    for limit in [0, MAX_SEARCH_LIMIT + 1, 100] {
        let error = SearchRequest::new("daft punk", limit)
            .validate()
            .expect_err("limit out of range must fail");
        assert!(matches!(
            error,
            MediaError::InvalidLimit { limit: bad, min: MIN_SEARCH_LIMIT, max: MAX_SEARCH_LIMIT } if bad == limit
        ));
    }

    for limit in [MIN_SEARCH_LIMIT, MAX_SEARCH_LIMIT] {
        let validated = SearchRequest::new("daft punk", limit)
            .validate()
            .expect("boundary limit accepted");
        assert_eq!(validated.limit, limit);
    }
}

#[test]
fn search_request_validate_rejects_invalid_queries() {
    for query in ["", "   ", "\u{0000}", "a\tb", "line\nbreak"] {
        let error = SearchRequest::new(query, 5)
            .validate()
            .expect_err("invalid query must fail");
        assert!(
            matches!(error, MediaError::InvalidQuery(_)),
            "query {query:?}: {error:?}"
        );
    }

    let too_long = "é".repeat(MAX_QUERY_CHARS + 1);
    let error = SearchRequest::new(too_long, 5)
        .validate()
        .expect_err("too long query must fail");
    assert!(matches!(error, MediaError::InvalidQuery(_)));

    let max_len = "é".repeat(MAX_QUERY_CHARS);
    let validated = SearchRequest::new(max_len.clone(), 1)
        .validate()
        .expect("max length accepted");
    assert_eq!(validated.query, max_len);
}
