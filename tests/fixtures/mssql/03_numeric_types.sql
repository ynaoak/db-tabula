CREATE TABLE financials (
    id INT IDENTITY(1,1) NOT NULL,
    amount DECIMAL(18, 2) NOT NULL,
    rate FLOAT NOT NULL,
    score REAL NOT NULL,
    big_count BIGINT NOT NULL DEFAULT 0,
    CONSTRAINT pk_financials PRIMARY KEY (id)
);
