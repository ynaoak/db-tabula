CREATE TABLE blobs (
    id INT IDENTITY(1,1) NOT NULL,
    name NVARCHAR(255) NOT NULL,
    data VARBINARY(MAX),
    thumbnail VARBINARY(8000),
    CONSTRAINT pk_blobs PRIMARY KEY (id)
);
