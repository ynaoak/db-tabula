CREATE TABLE content (
    id INT IDENTITY(1,1) NOT NULL,
    title NVARCHAR(255) NOT NULL,
    body NVARCHAR(MAX),
    summary NVARCHAR(500),
    CONSTRAINT pk_content PRIMARY KEY (id)
);
